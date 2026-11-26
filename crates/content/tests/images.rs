//! Pictures through the stage double: decoded at the size the view shows them, sent to an image
//! slot, sent again sharper when shown larger, given back when nothing shows them, and sent
//! smaller when the Stage refuses one.

use lince_content::harness::{headless_content, StageDouble};
use lince_content::image::ImageFit;
use lince_content::rows::Role;
use lince_content::style::{LayoutStyle, Visual};
use lince_content::text::face_from_bytes;
use lince_content::world::World;
use lince_wire::{FontDb, Kind, Lod, UiEvent};
use std::rc::Rc;
use std::sync::Arc;

const LATO: &[u8] = include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../institute/assets/fonts/Lato/Lato-Regular.ttf"));

fn double() -> StageDouble {
    let mut db = FontDb::default();
    db.push(face_from_bytes(Arc::new(LATO.to_vec()), 0).unwrap());
    let (c, block) = headless_content(Arc::new(db)).unwrap();
    StageDouble::new(c, block, [1280.0, 800.0])
}

fn png(w: u32, h: u32) -> Arc<[u8]> {
    let img = image::RgbaImage::from_fn(w, h, |x, y| image::Rgba([(x % 256) as u8, (y % 256) as u8, 128, 255]));
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).unwrap();
    Arc::from(out.into_inner())
}

#[test]
fn a_picture_is_sent_at_the_size_it_is_shown_and_given_back_when_gone() {
    let mut d = double();
    let key = d.w().image_from_bytes(png(1600, 1200));
    d.w().add_item(1, "Photo", Rc::new(move |w: &mut World, _, root| {
        let n = w.image(root, LayoutStyle::default().fixed(200.0, 150.0), Visual::NONE, key, ImageFit::Contain);
        w.semantics(n, lince_content::rows::Semantics { role: Role::Image, name: Some("A gradient".into()), ..Default::default() });
    }));
    d.place(1, [0.0, 0.0], [300.0, 200.0], Lod::Live);
    d.pump();
    d.pump();
    // Shown at 200 × 150 device px: a version of 256 × 192, not the 1,600 × 1,200 picture.
    assert_eq!(d.images.len(), 1, "one slot");
    let (&slot, (size, px)) = d.images.iter().next().unwrap();
    assert_eq!(*size, [256, 192]);
    assert_eq!(px.len(), 256 * 192 * 4);
    let prims = d.prims(1);
    assert!(prims.iter().any(|(p, _)| p.kind_bits() == Kind::Image as u32 && p.style >> 12 == slot), "an image prim names the slot");
    assert!(prims.iter().any(|(p, _)| p.kind_bits() == Kind::Rect as u32 && p.colour >> 24 == 255), "a placeholder of the picture's average colour under it");
    // Shown three times larger: a sharper version replaces it in the same slot.
    d.zoom = 3.0;
    d.relevel();
    d.pump();
    d.pump();
    assert_eq!(d.images[&slot].0, [1024, 768], "sharper, same slot");
    // Gone: the slot is given back, and comes back to Content after a frame.
    d.w().release_item(1);
    d.pump();
    d.pump();
    assert!(d.images.is_empty(), "nothing shows it: dropped");
    assert_eq!(d.c.w.images.resident, 0);
}

#[test]
fn a_refused_version_is_sent_again_at_half_its_size() {
    let mut d = double();
    let key = d.w().image_from_bytes(png(1600, 1200));
    d.w().add_item(1, "Photo", Rc::new(move |w: &mut World, _, root| {
        w.image(root, LayoutStyle::default().fixed(400.0, 300.0), Visual::NONE, key, ImageFit::Fill);
    }));
    d.place(1, [0.0, 0.0], [500.0, 400.0], Lod::Live);
    d.pump();
    d.pump();
    let (&slot, (size, _)) = d.images.iter().next().unwrap();
    assert_eq!(*size, [512, 384]);
    d.send(UiEvent::ImageFailed { slot });
    d.pump();
    d.pump();
    assert_eq!(d.images[&slot].0, [256, 192], "half the refused size, same slot");
}

#[test]
fn a_picture_that_is_not_one_draws_its_placeholder_only() {
    let mut d = double();
    let key = d.w().image_from_bytes(Arc::from(b"not a picture".to_vec()));
    d.w().add_item(1, "Broken", Rc::new(move |w: &mut World, _, root| {
        w.image(root, LayoutStyle::default().fixed(100.0, 100.0), Visual::NONE, key, ImageFit::Contain);
    }));
    d.place(1, [0.0, 0.0], [200.0, 200.0], Lod::Live);
    d.pump();
    d.pump();
    assert!(d.images.is_empty());
    assert!(d.c.w.images.entries[&key].error.is_some(), "why it cannot be shown is kept");
}

/// A picture card's summary shows its picture (C-107). One the tool names, drawn as a summary
/// before the item was ever built, gets a thumbnail at the summary's largest drawn size (the box
/// at the Live threshold, 0.45). A card whose root shows a picture filling it is one by itself:
/// while it is built its summary shows its Live version, once let go the thumbnail made
/// meanwhile, and when it is removed the thumbnail is given back.
#[test]
fn a_picture_cards_summary_shows_its_picture() {
    use lince_content::style::Sizing;
    use lince_content::world::Builder;
    let mut d = double();
    let (k1, k2) = (d.w().image_from_bytes(png(1600, 1200)), d.w().image_from_bytes(png(800, 600)));
    let card = |key| -> Builder {
        Rc::new(move |w: &mut World, _, root| {
            w.image(root, LayoutStyle::default().w(Sizing::Fill(1.0)).h(Sizing::Fill(1.0)), Visual::NONE, key, ImageFit::Fill);
        })
    };
    d.w().add_item(1, "Picture 1", card(k1));
    d.w().add_item(2, "Picture 2", card(k2));
    let image_slot = |d: &StageDouble, item| d.prims(item).iter().find(|(p, _)| p.kind_bits() == Kind::Image as u32).map(|(p, _)| p.style >> 12);
    // Zoomed out from the start: a summary never built, its picture named by the tool.
    d.w().summary_picture_key(2, Some((k2, ImageFit::Fill)));
    d.place(2, [400.0, 0.0], [320.0, 180.0], Lod::Summary);
    d.pump();
    d.pump();
    assert!(!d.c.w.items[&2].is_live(), "never built");
    let slot2 = image_slot(&d, 2).expect("the summary draws the picture");
    assert_eq!(d.images[&slot2].0, [108, 81], "the 800 × 600 picture within the box at 0.45 (144 × 81)");
    let prims = d.prims(2);
    assert!(prims.iter().any(|(p, _)| p.kind_bits() == Kind::Rect as u32 && p.colour >> 24 == 170), "a band behind the title");
    assert!(d.glyph_count(2) > 0, "and the title");
    // A card whose root shows a picture filling it: built, its summary shows the Live version.
    d.place(1, [0.0, 0.0], [320.0, 180.0], Lod::Live);
    d.pump();
    d.pump();
    let live = d.c.w.images.entries[&k1].slot.expect("a Live version");
    let decoded = d.c.w.images.stats.thumbs_decoded;
    assert!(d.c.w.images.entries[&k1].thumb_ready.is_some(), "its thumbnail made with the Live version (C-111)");
    d.demand(1, Lod::Summary);
    d.pump();
    d.pump();
    assert_eq!(image_slot(&d, 1), Some(live), "while built, the Live version");
    // Let go: the Live version goes; the thumbnail made with it serves the summary, no decode.
    d.w().release_item(1);
    d.pump();
    d.pump();
    let thumb = image_slot(&d, 1).expect("still the picture");
    assert_ne!(thumb, live);
    assert_eq!(d.images[&thumb].0, [108, 81]);
    assert_eq!((d.c.w.images.stats.thumbs_decoded, d.c.w.images.stats.thumbs_from_live), (decoded, 1), "sent, not decoded again");
    // It looks like the thumbnail a decode of the bytes makes.
    let reference = lince_content::image::decode_thumb(&png(1600, 1200), [144, 81]).unwrap();
    let diff = d.images[&thumb].1.iter().zip(reference.pixels.iter()).map(|(a, b)| a.abs_diff(*b) as u64).sum::<u64>() / reference.pixels.len() as u64;
    assert!(diff <= 12, "mean difference {diff} per channel");
    assert!(!d.images.contains_key(&live), "the Live version was given back");
    // Removed: the thumbnail is given back too.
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
    d.w().add_item(3, "Picture 3", Rc::new(|_: &mut World, _, _| {}));
    d.w().summary_picture(3, "blob:pic-3", 1 << 20, ImageFit::Fill);
    d.pump();
    let fetches = |d: &StageDouble| -> Vec<u64> {
        d.c.w.store.out.iter().filter_map(|r| match r {
            Request::Fetch { id, source, .. } if &**source == "blob:pic-3" => Some(*id),
            _ => None,
        }).collect()
    };
    assert!(fetches(&d).is_empty(), "not shown: not fetched");
    d.place(3, [0.0, 0.0], [320.0, 180.0], Lod::Summary);
    d.pump();
    let f = fetches(&d);
    assert_eq!(f.len(), 1, "shown as a summary: fetched once");
    d.c.bus.push_back(Envelope { stamp: 1, body: Body::Fetched { id: f[0], result: Ok(png(800, 600)) } });
    d.pump();
    d.pump();
    d.pump();
    let e = &d.c.w.images.entries[&d.c.w.images.sources["blob:pic-3"]];
    let (slot, size) = e.thumb.expect("a thumbnail");
    assert_eq!(size, [108, 81]);
    assert!(e.bytes.is_none(), "the bytes went once the thumbnail came");
    assert!(d.images.contains_key(&slot));
    assert!(d.prims(3).iter().any(|(p, _)| p.kind_bits() == Kind::Image as u32 && p.style >> 12 == slot));
}

/// A picture by source: one fetch per source however many nodes show it, nothing to send before
/// its bytes land, then decoded at the size shown; when nothing shows it, its slot and bytes go,
/// and a fetch still on its way is cancelled.
#[test]
fn a_picture_by_source_is_fetched_once_and_let_go_when_nothing_shows_it() {
    use lince_content::bus::{Body, Envelope, Request};
    let mut d = double();
    d.w().add_item(1, "Photos", Rc::new(|w: &mut World, _, root| {
        for _ in 0..3 {
            w.image_source(root, LayoutStyle::default().fixed(100.0, 75.0), Visual::NONE, "blob:photo-1", 1 << 20, ImageFit::Contain);
        }
    }));
    d.place(1, [0.0, 0.0], [400.0, 300.0], Lod::Live);
    d.pump();
    let fetches: Vec<u64> = d.c.w.store.out.iter().filter_map(|r| match r {
        Request::Fetch { id, source, .. } if &**source == "blob:photo-1" => Some(*id),
        _ => None,
    }).collect();
    assert_eq!(fetches.len(), 1, "one fetch for three nodes");
    assert!(d.images.is_empty(), "nothing to send before the bytes");
    // The bytes land: decoded at the size the nodes show, sent once for the three.
    d.c.bus.push_back(Envelope { stamp: 1, body: Body::Fetched { id: fetches[0], result: Ok(png(800, 600)) } });
    d.pump();
    d.pump();
    assert_eq!(d.images.len(), 1, "one slot for the three nodes");
    assert_eq!(d.images.values().next().unwrap().0, [128, 96]);
    assert_eq!(d.c.w.images.stats.landed, 1);
    // Gone: the slot is given back and the bytes are let go.
    d.w().release_item(1);
    d.pump();
    d.pump();
    assert!(d.images.is_empty(), "the slot went");
    assert!(d.c.w.images.sources.is_empty() && d.c.w.images.entries.is_empty(), "the bytes went");
    // A picture whose bytes never came: its fetch is cancelled when its node goes.
    d.w().add_item(2, "Far", Rc::new(|w: &mut World, _, root| {
        w.image_source(root, LayoutStyle::default().fixed(100.0, 75.0), Visual::NONE, "https://far.example/away.png", 4 << 20, ImageFit::Contain);
    }));
    d.place(2, [0.0, 400.0], [200.0, 100.0], Lod::Live);
    d.pump();
    let far = d.c.w.store.out.iter().rev().find_map(|r| match r {
        Request::Fetch { id, .. } => Some(*id),
        _ => None,
    }).unwrap();
    d.w().release_item(2);
    d.pump();
    assert!(d.c.w.store.out.iter().any(|r| matches!(r, Request::CancelFetch { id } if *id == far)), "cancelled");
    assert_eq!(d.c.w.images.stats.cancelled, 1);
}
