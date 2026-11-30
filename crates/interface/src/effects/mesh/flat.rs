//! A mesh effect on a flat canvas: its picture in the item (the old flat canvas showed a mesh
//! effect's preview image in its item, `shader_effects/sphere.rs` at 51684cbe: the output image,
//! drawn over the item, wherever the view was not spatial).
//!
//! - **The picture** is the mesh's ([`super::picture`]): the geometry the item's body is built
//!   from, drawn once on a worker when that geometry lands, at the item's size (within
//!   [`super::PICTURE_MAX`]), transparent around the mesh. Nothing runs per frame: a deformation
//!   or colour that reads the time is drawn at time 0.
//! - **Shown** over the item's own content while its canvas is flat (in a 3D view the mesh is the
//!   item's body), through its builder: the first picture wraps it once — the item's root holds
//!   its own content, then the picture over it, both filling the root. An item no longer showing
//!   a mesh effect shows no picture.
//! - **Not** for an item whose effect shows on a floating face (the face shows it).
//!
//! Under the gate of mesh effects (`mesh-effect`), as everything that makes their geometry.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use lince_content::image::{ImageFit, ImageKey};
use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::NodeKind;
use lince_content::style::{Dir, LayoutStyle, Sizing, Visual};
use lince_content::vocab::ItemId;
use lince_content::world::{Builder, World};
use lince_controls::look;
use lince_world::effect::mesh::Geometry;

/// The pictures of the items that show a mesh effect, by item: what each shows (`None`: none
/// now), in the item's kept scope.
#[derive(Default)]
pub(crate) struct Pictures {
    shown: RefCell<HashMap<ItemId, Signal<Option<ImageKey>>>>,
}

impl Pictures {
    /// `item`'s mesh `g` landed, for an item of `size` logical px: its picture drawn on a worker
    /// and shown.
    pub(crate) fn landed(self: &Rc<Self>, w: &mut World, item: ItemId, g: Arc<Geometry>, size: [f32; 2]) {
        let px = size.map(|s| if s.is_finite() { s.round().max(0.0) as u32 } else { 0 });
        if px[0] == 0 || px[1] == 0 {
            return;
        }
        let me = self.clone();
        w.job(
            move || super::picture(&g, px, 0),
            move |w: &mut World, drawn: Result<Arc<[u8]>, String>| {
                let Ok(bytes) = drawn else { return };
                if !w.items.contains_key(&item) {
                    return;
                }
                let key = w.image_from_bytes(bytes);
                let shown = me.signal(w, item);
                w.set(shown, Some(key));
            },
        );
    }

    /// These items show a mesh effect no more: their pictures go (after the matching that found
    /// it, never inside it).
    pub(crate) fn gone(&self, w: &mut World, items: &[ItemId]) {
        let gone: Vec<Signal<Option<ImageKey>>> = {
            let mut shown = self.shown.borrow_mut();
            items.iter().filter_map(|item| shown.remove(item)).collect()
        };
        if gone.is_empty() {
            return;
        }
        w.poster().post(move |w: &mut World| {
            for s in gone {
                if w.rt.signal_alive(s.id) {
                    w.set(s, None);
                }
            }
        });
    }

    /// The signal of `item`'s picture; the first wraps the item's builder ([`with_picture`]).
    fn signal(&self, w: &mut World, item: ItemId) -> Signal<Option<ImageKey>> {
        if let Some(s) = self.shown.borrow().get(&item).copied().filter(|s| w.rt.signal_alive(s.id)) {
            return s;
        }
        let kept = w.kept_scope(item);
        let s = w.within(kept, |w| w.signal(None));
        self.shown.borrow_mut().insert(item, s);
        if let Some(build) = w.items.get(&item).and_then(|it| it.builder.clone()) {
            w.set_builder(item, with_picture(build, s));
        }
        s
    }
}

/// Whether the canvas shows its workspace flat.
fn flat(w: &mut World) -> bool {
    let Some(p) = w.ext::<crate::store::Placing>() else { return true };
    let canvas = p.canvas.get();
    !w.get(p.workspace.model().spatial).get(&canvas).copied().unwrap_or(false)
}

/// `build` with `picture` over what it builds, while the canvas is flat: the root places its
/// two children freely, the item's own content and the picture, each filling it.
fn with_picture(build: Builder, picture: Signal<Option<ImageKey>>) -> Builder {
    Rc::new(move |w: &mut World, item: ItemId, root| {
        let fill = |dir: Dir| LayoutStyle { dir, ..LayoutStyle::default() }.w(Sizing::Fill(1.0)).h(Sizing::Fill(1.0));
        w.set_layout(root, fill(Dir::Free));
        let content = w.node(root, NodeKind::Box, fill(Dir::Column), Visual::NONE);
        build(w, item, content);
        let over = w.node(root, NodeKind::Box, fill(Dir::Free), Visual::NONE);
        look::keyed(
            w,
            over,
            move |w| if flat(w) { w.get(picture).into_iter().collect() } else { Vec::new() },
            |w, parent, key: &ImageKey| w.image(parent, LayoutStyle::default().w(Sizing::Fill(1.0)).h(Sizing::Fill(1.0)), Visual::NONE, *key, ImageFit::Contain),
        );
    })
}
