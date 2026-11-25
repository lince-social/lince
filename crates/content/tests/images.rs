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
