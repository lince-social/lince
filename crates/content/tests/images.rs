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
