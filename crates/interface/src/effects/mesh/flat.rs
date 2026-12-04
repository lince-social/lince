//! A mesh effect on a flat canvas: its picture in the item (the old flat canvas showed a mesh
//! effect's preview image in its item, `shader_effects/sphere.rs` at 51684cbe: the output image,
//! drawn over the item, wherever the view was not spatial).
//!
//! - **The picture** is the mesh's ([`super::picture`]): the geometry the item's body is built
//!   from, drawn on a worker when that geometry lands, at the item's size (within
//!   [`super::PICTURE_MAX`]), transparent around the mesh.
//! - **Moving with the time** where its stages read it and motion is allowed (the old preview
//!   moved): drawn again on a worker at the time since it landed ([`Moving`]: the stages parsed
//!   once, the triangles kept, each distinct vertex evaluated once, about 4 ms a picture for the
//!   Showoff's sphere), its pixels sent to the picture's slot. Only while a node shows the picture
//!   — the item built, so in view, and its canvas flat —, at a moving mesh's rate
//!   ([`lince_world::effect::mesh::moving_rate`]: 10 times a second at the item's full size and
//!   in proportion to the size it is shown at, within 2 and 30), never more often than four times
//!   the time a picture takes; nothing runs otherwise.
//! - **Shown** over the item's own content while its canvas is flat (in a 3D view the mesh is the
//!   item's body), through its builder: the first picture wraps it once — the item's root holds
//!   its own content, then the picture over it, both filling the root. An item no longer showing
//!   a mesh effect shows no picture.
//! - **Not** for an item whose effect shows on a floating face (the face shows it).
//! - **Drawn by the GPU** where moving meshes are (the gate `mesh-motion`, stage DR-117): a
//!   picture that moves is then no CPU picture at all but an effect image of the Stage's, made
//!   from the mesh's recipe ([`super::Plan::picture_recipe`]) and shown by Content's preview node
//!   (`World::effect_preview_adapted`) in the picture's place: the GPU draws the mesh's triangles
//!   at the time while the node is in view, at the same rate as the CPU's picture (the Stage
//!   applies `moving_rate` to the scale it shows it at), and the CPU does nothing per picture. A
//!   mesh whose stages the GPU cannot run keeps the CPU's [`Moving`].
//!
//! Under the gate of mesh effects (`mesh-effect`), as everything that makes their geometry.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use std::cell::Cell;

use lince_content::effect_preview::{Adapted, Preview};
use lince_content::image::{ImageFit, ImageKey};
use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::NodeKind;
use lince_content::style::{Dir, LayoutStyle, Sizing, Visual};
use lince_content::vocab::ItemId;
use lince_content::world::{Builder, World};
use lince_controls::look;
use lince_world::effect::mesh::Geometry;

/// What an item's picture is: an image the CPU drew, or the GPU's effect image of the mesh's
/// recipe for a box of the given size (stage DR-117).
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Picture {
    Image(ImageKey),
    Gpu(Arc<str>, [u32; 2]),
}

/// The pictures of the items that show a mesh effect, by item: what each shows (`None`: none
/// now), in the item's kept scope, and those that move with the time on the CPU.
#[derive(Default)]
pub(crate) struct Pictures {
    shown: RefCell<HashMap<ItemId, Signal<Option<Picture>>>>,
    moving: RefCell<HashMap<ItemId, Rc<Moving>>>,
}

/// A picture that moves with the time: its mesh made ready to be built at any time, drawn again
/// while nodes show it.
pub(crate) struct Moving {
    item: ItemId,
    key: ImageKey,
    prepared: Arc<lince_world::effect::mesh::Prepared>,
    plan: super::Plan,
    px: [u32; 2],
    started: std::time::Instant,
    /// The nodes showing it, and whether its loop runs (a picture drawing or one due).
    nodes: Cell<u32>,
    running: Cell<bool>,
}

impl Moving {
    /// A node shows it: its loop starts if it was not running.
    fn show(self: &Rc<Self>, w: &mut World) {
        self.nodes.set(self.nodes.get() + 1);
        if !self.running.replace(true) {
            self.tick(w);
        }
    }

    fn hide(&self) {
        self.nodes.set(self.nodes.get().saturating_sub(1));
    }

    /// The picture at this time drawn on a worker and sent; the next one after the period its
    /// shown size asks for. Stops when no node shows it, or when it was replaced.
    fn tick(self: &Rc<Self>, w: &mut World) {
        let current = w.ext::<super::super::Installed>().is_some_and(|e| {
            e.bodies
                .pictures
                .moving
                .borrow()
                .get(&self.item)
                .is_some_and(|m| Rc::ptr_eq(m, self))
        });
        if self.nodes.get() == 0 || !current {
            self.running.set(false);
            return;
        }
        let (prepared, inputs, px) = (
            self.prepared.clone(),
            self.plan.inputs(self.started.elapsed().as_secs_f32()),
            self.px,
        );
        let me = self.clone();
        let begun = std::time::Instant::now();
        w.job(
            move || {
                let g = prepared.at(&inputs).map_err(|_| ())?;
                super::picture_rgba(&g, px, 0).map_err(|_| ())
            },
            move |w: &mut World, drawn: Result<image::RgbaImage, ()>| {
                let took = begun.elapsed().as_secs_f32();
                if let Ok(img) = drawn {
                    let size = [img.width(), img.height()];
                    w.set_image_pixels(me.key, size, Arc::from(img.into_raw()));
                }
                let k = w
                    .items
                    .get(&me.item)
                    .map_or(1.0, |it| it.scale * it.px_per_logical);
                let rate = lince_world::effect::mesh::moving_rate(k);
                let period = (1.0 / rate).max(4.0 * took);
                let next = me.clone();
                w.after((period * 1.0e9) as u64, move |w| next.tick(w));
            },
        );
    }
}

impl Pictures {
    /// `item`'s mesh `g` landed, built from `plan`: its picture drawn on a worker and shown,
    /// and drawn again with the time where it moves ([`Moving`]).
    pub(crate) fn landed(
        self: &Rc<Self>,
        w: &mut World,
        item: ItemId,
        g: Arc<Geometry>,
        plan: &super::Plan,
    ) {
        let px = plan.inputs.size.map(|s| {
            if s.is_finite() {
                s.round().max(0.0) as u32
            } else {
                0
            }
        });
        if px[0] == 0 || px[1] == 0 {
            return;
        }
        let me = self.clone();
        let plan = plan.clone();
        let moves = !plan.inputs.still;
        let ready = plan.clone();
        w.job(
            move || {
                if moves && let Some(recipe) = ready.picture_recipe() {
                    return Ok::<_, String>(Err(recipe));
                }
                let bytes = super::picture(&g, px, 0)?;
                let prepared = if moves {
                    ready.prepare().ok().filter(|p| p.moves()).map(Arc::new)
                } else {
                    None
                };
                Ok::<_, String>(Ok((bytes, prepared)))
            },
            move |w: &mut World,
                  drawn: Result<
                Result<(Arc<[u8]>, Option<Arc<lince_world::effect::mesh::Prepared>>), Arc<str>>,
                String,
            >| {
                let Ok(drawn) = drawn else { return };
                if !w.items.contains_key(&item) {
                    return;
                }
                let (bytes, prepared) = match drawn {
                    Ok(cpu) => cpu,
                    Err(recipe) => {
                        me.moving.borrow_mut().remove(&item);
                        let shown = me.signal(w, item);
                        w.set(shown, Some(Picture::Gpu(recipe, px)));
                        return;
                    }
                };
                let key = w.image_from_bytes(bytes);
                match prepared {
                    Some(prepared) => {
                        let moving = Rc::new(Moving {
                            item,
                            key,
                            prepared,
                            plan: plan.clone(),
                            px,
                            started: std::time::Instant::now(),
                            nodes: Cell::new(0),
                            running: Cell::new(false),
                        });
                        me.moving.borrow_mut().insert(item, moving);
                    }
                    None => {
                        me.moving.borrow_mut().remove(&item);
                    }
                }
                let shown = me.signal(w, item);
                w.set(shown, Some(Picture::Image(key)));
            },
        );
    }

    /// The moving picture of `item` showing `key`, if it moves.
    fn moving_for(&self, item: ItemId, key: ImageKey) -> Option<Rc<Moving>> {
        self.moving
            .borrow()
            .get(&item)
            .filter(|m| m.key == key)
            .cloned()
    }

    /// These items show a mesh effect no more: their pictures go (after the matching that found
    /// it, never inside it).
    pub(crate) fn gone(&self, w: &mut World, items: &[ItemId]) {
        {
            let mut moving = self.moving.borrow_mut();
            for item in items {
                moving.remove(item);
            }
        }
        let gone: Vec<Signal<Option<Picture>>> = {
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
    fn signal(&self, w: &mut World, item: ItemId) -> Signal<Option<Picture>> {
        if let Some(s) = self
            .shown
            .borrow()
            .get(&item)
            .copied()
            .filter(|s| w.rt.signal_alive(s.id))
        {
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
    let Some(p) = w.ext::<crate::store::Placing>() else {
        return true;
    };
    let canvas = p.canvas.get();
    !w.get(p.workspace.model().spatial)
        .get(&canvas)
        .copied()
        .unwrap_or(false)
}

/// `build` with `picture` over what it builds, while the canvas is flat: the root places its
/// two children freely, the item's own content and the picture, each filling it.
fn with_picture(build: Builder, picture: Signal<Option<Picture>>) -> Builder {
    Rc::new(move |w: &mut World, item: ItemId, root| {
        let fill = |dir: Dir| {
            LayoutStyle {
                dir,
                ..LayoutStyle::default()
            }
            .w(Sizing::Fill(1.0))
            .h(Sizing::Fill(1.0))
        };
        w.set_layout(root, fill(Dir::Free));
        let content = w.node(root, NodeKind::Box, fill(Dir::Column), Visual::NONE);
        build(w, item, content);
        let over = w.node(root, NodeKind::Box, fill(Dir::Free), Visual::NONE);
        look::keyed(
            w,
            over,
            move |w| {
                if flat(w) {
                    w.get(picture).into_iter().collect()
                } else {
                    Vec::new()
                }
            },
            move |w, parent, picture: &Picture| {
                let whole = LayoutStyle::default()
                    .w(Sizing::Fill(1.0))
                    .h(Sizing::Fill(1.0));
                let key = match picture {
                    Picture::Image(key) => *key,
                    Picture::Gpu(recipe, size) => {
                        let preview = Preview {
                            text: recipe.clone(),
                            size: *size,
                            frozen: false,
                            effect: 0,
                        };
                        let adapted = Adapted {
                            program: recipe.clone(),
                            steps: 0,
                            frozen: false,
                        };
                        return w
                            .effect_preview_adapted(parent, whole, Visual::NONE, &preview, &adapted)
                            .unwrap_or_else(|| {
                                w.node(parent, NodeKind::Box, LayoutStyle::default(), Visual::NONE)
                            });
                    }
                };
                let n = w.image(parent, whole, Visual::NONE, key, ImageFit::Contain);
                if let Some(m) = w
                    .ext::<super::super::Installed>()
                    .and_then(|e| e.bodies.pictures.moving_for(item, key))
                {
                    m.show(w);
                    w.on_cleanup(move |_| m.hide());
                }
                n
            },
        );
    })
}
