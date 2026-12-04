//! Native strokes retain their original coordinates when the canvas resizes.
mod assets;
#[path = "../../nucleus/src/drawing.rs"]
mod model;
pub mod raster;
pub use assets::{Asset, Command, Format, PREFIX, Registry};
use lince_content::{
    bus::{RecordId, SaveOutcome},
    image::{ImageFit, ImageKey},
    jobs::JobId,
    reactive::{RtExt, Signal},
    rows::{NodeIdx, NodeKind, Role, Semantics, ValueSpec},
    style::{LayoutStyle, Sizing, Visual},
    vocab::{FileMode, FileScope, ItemId},
    world::{Builder, ShellEvent, World},
};
use lince_controls::look;
pub use model::{Drawing, Stroke};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::Arc,
};
pub type Place = fn(&mut World, Drawing, Option<(RecordId, Option<String>)>);
pub struct Canvas {
    item: ItemId,
    drawing: RefCell<Arc<Drawing>>,
    redo: RefCell<Vec<Stroke>>,
    colour: Cell<[u8; 4]>,
    width: Cell<f32>,
    active: Cell<bool>,
    stamp: Cell<u64>,
    paint: Cell<Option<JobId>>,
    cache: Arc<std::sync::Mutex<Option<(Arc<Drawing>, image::RgbaImage)>>>,
    picture: Signal<Option<ImageKey>>,
    status: Signal<Arc<str>>,
    target: Cell<Option<RecordId>>,
    replace: RefCell<Option<String>>,
    saving: Cell<bool>,
    export: Cell<Option<Format>>,
    place: Place,
}
impl Canvas {
    pub fn new(
        w: &mut World,
        item: ItemId,
        drawing: Drawing,
        target: Option<(RecordId, Option<String>)>,
        place: Place,
    ) -> Rc<Self> {
        let (target, replace) = target.map_or((None, None), |(id, r)| (Some(id), r));
        Rc::new(Self {
            item,
            drawing: RefCell::new(Arc::new(drawing)),
            redo: Default::default(),
            colour: Cell::new([24, 24, 24, 255]),
            width: Cell::new(5.),
            active: Cell::new(false),
            stamp: Cell::new(0),
            paint: Cell::new(None),
            cache: Default::default(),
            picture: w.signal(None),
            status: w.signal("".into()),
            target: Cell::new(target),
            replace: RefCell::new(replace),
            saving: Cell::new(false),
            export: Cell::new(None),
            place,
        })
    }
    pub fn data(&self) -> Arc<Drawing> {
        self.drawing.borrow().clone()
    }
    fn dirty(self: &Rc<Self>, w: &mut World) {
        self.stamp.set(self.stamp.get().wrapping_add(1));
        self.render(w);
    }
    fn render(self: &Rc<Self>, w: &mut World) {
        if self.paint.get().is_some() {
            return;
        }
        let version = self.stamp.get();
        let drawing = self.data();
        let c = self.clone();
        let cache = self.cache.clone();
        let job = w.job(
            move || {
                use image::ImageEncoder;
                let mut stored = cache
                    .lock()
                    .map_err(|_| "Drawing buffer unavailable".to_owned())?;
                if let Some((old, pixels)) = stored.as_mut() {
                    raster::update(old, &drawing, pixels)?;
                    *old = drawing;
                } else {
                    let pixels = raster::pixels(&drawing)?;
                    *stored = Some((drawing, pixels));
                }
                let (_, pixels) = stored.as_ref().ok_or("Drawing buffer unavailable")?;
                let mut png = Vec::new();
                image::codecs::png::PngEncoder::new(&mut png)
                    .write_image(
                        pixels.as_raw(),
                        pixels.width(),
                        pixels.height(),
                        image::ExtendedColorType::Rgba8,
                    )
                    .map_err(|e| e.to_string())?;
                Ok::<_, String>(png)
            },
            move |w, result| {
                c.paint.take();
                match result {
                    Ok(png) => {
                        let img = w.image_from_bytes(png.into());
                        w.set(c.picture, Some(img));
                    }
                    Err(e) => w.set(c.status, e.into()),
                }
                if version != c.stamp.get() {
                    c.render(w);
                }
            },
        );
        self.paint.set(Some(job));
    }
    /// The Sand as it was: its title, the stroke controls, the white surface (the Sand's width,
    /// the drawing's proportions), the outputs and the status.
    pub fn builder(self: &Rc<Self>) -> Builder {
        let state = self.clone();
        Rc::new(move |w, _, root| {
            let p = &state;
            let body = w.node(
                root,
                NodeKind::Scroll,
                LayoutStyle::column()
                    .w(Sizing::Fill(1.))
                    .h(Sizing::Fill(1.))
                    .scroll_y()
                    .gap(8.)
                    .pad(12.),
                Visual {
                    fill: look::PANEL,
                    ..Visual::NONE
                },
            );
            look::label(w, body, 22., look::INK, "Drawing Sand");
            let row = Self::row(w, body);
            let c = p.clone();
            Self::button(w, row, "Undo", move |w| {
                let stroke = Arc::make_mut(&mut *c.drawing.borrow_mut()).strokes.pop();
                if let Some(s) = stroke {
                    c.redo.borrow_mut().push(s);
                    c.dirty(w);
                }
            });
            let c = p.clone();
            Self::button(w, row, "Redo", move |w| {
                if let Some(s) = c.redo.borrow_mut().pop() {
                    Arc::make_mut(&mut *c.drawing.borrow_mut()).strokes.push(s);
                    c.dirty(w);
                }
            });
            let c = p.clone();
            Self::button(w, row, "Clear", move |w| {
                Arc::make_mut(&mut *c.drawing.borrow_mut()).strokes.clear();
                c.redo.borrow_mut().clear();
                c.dirty(w);
            });
            for (label, colour) in [
                ("Black", [24, 24, 24, 255]),
                ("Red", [200, 35, 55, 255]),
                ("Blue", [30, 100, 210, 255]),
            ] {
                let c = p.clone();
                Self::button(w, row, label, move |_| c.colour.set(colour));
            }
            for (label, width) in [("Thin", 2.), ("Medium", 5.), ("Thick", 12.)] {
                let c = p.clone();
                Self::button(w, row, label, move |_| c.width.set(width));
            }
            let c = p.clone();
            Self::button(w, row, "Paste native", move |w| {
                let p = c.clone();
                w.paste_as(
                    body,
                    &["text/plain;charset=utf-8", "text/plain"],
                    move |w, _, b| {
                        let result = (|| {
                            if b.len() > 4 * 1024 * 1024 {
                                return Err("Drawing exceeds 4 MiB".into());
                            }
                            let raw = std::str::from_utf8(&b)
                                .ok()
                                .and_then(|s| s.strip_prefix("lince-drawing:"))
                                .ok_or("Clipboard contains no native drawing")?;
                            let d: Drawing =
                                serde_json::from_str(raw).map_err(|e| e.to_string())?;
                            d.validate()?;
                            Ok::<_, String>(d)
                        })();
                        match result {
                            Ok(d) => {
                                p.drawing.replace(Arc::new(d));
                                p.redo.borrow_mut().clear();
                                p.dirty(w);
                            }
                            Err(e) => w.set(p.status, e.into()),
                        }
                    },
                );
            });
            let c = p.clone();
            let canvas = w.node(
                body,
                NodeKind::Box,
                LayoutStyle::column().w(Sizing::Fill(1.)),
                Visual {
                    fill: 0xffffffff,
                    ..Visual::NONE
                },
            );
            w.effect(move |w| {
                let padding =
                    lince_controls::theme::number(w, lince_controls::theme::Token::Padding) * 12.
                        / 8.;
                let width = (w.item_size(c.item)[0] - 2. * padding).max(16.);
                let drawing = c.data();
                let h = width * drawing.height as f32 / drawing.width as f32;
                w.set_layout(canvas, LayoutStyle::column().fixed(width, h));
                if let Some(img) = w.get(c.picture) {
                    w.image(
                        canvas,
                        LayoutStyle::default().fixed(width, h),
                        Visual::NONE,
                        img,
                        ImageFit::Fill,
                    );
                }
            });
            w.semantics(
                canvas,
                Semantics {
                    role: Role::Group,
                    name: Some("Drawing surface".into()),
                    ..Default::default()
                },
            );
            let c = p.clone();
            w.rows.handlers.entry(canvas).or_default().value = Some((
                ValueSpec {
                    axes: [true, true],
                    steps: [0, 0],
                    thumb: None,
                },
                Rc::new(move |w, _, at, phase| {
                    let begin = phase == lince_wire::ValuePhase::Begin;
                    if !begin && !c.active.get() {
                        return;
                    }
                    let mut state = c.drawing.borrow_mut();
                    let d = Arc::make_mut(&mut *state);
                    let xy = [
                        at[0].clamp(0., 1.) * d.width as f32,
                        at[1].clamp(0., 1.) * d.height as f32,
                    ];
                    if begin {
                        d.strokes.push(Stroke {
                            width: c.width.get(),
                            color: c.colour.get(),
                            points: vec![xy],
                        });
                    } else if let Some(s) = d.strokes.last_mut()
                        && s.points.last() != Some(&xy)
                    {
                        s.points.push(xy);
                    } else {
                        if phase == lince_wire::ValuePhase::End {
                            c.active.set(false);
                        }
                        return;
                    }
                    if let Err(e) = d.validate() {
                        if begin {
                            d.strokes.pop();
                        } else if let Some(s) = d.strokes.last_mut() {
                            s.points.pop();
                        }
                        c.active.set(false);
                        w.set(c.status, e.into());
                        return;
                    }
                    c.active.set(phase != lince_wire::ValuePhase::End);
                    if begin {
                        c.redo.borrow_mut().clear();
                    }
                    drop(state);
                    c.dirty(w);
                }),
            ));
            w.hit_dirty.insert(p.item);
            p.outputs(w, body);
            p.render(w);
            let c = p.clone();
            w.on_cleanup(move |w| {
                c.active.set(false);
                c.export.take();
                if let Some(id) = c.paint.take() {
                    w.cancel_job(id);
                }
            });
        })
    }
    /// A wrapping row of the Sand: 4 between its buttons and its lines.
    fn row(w: &mut World, parent: NodeIdx) -> NodeIdx {
        w.node(
            parent,
            NodeKind::Box,
            LayoutStyle::wrap().w(Sizing::Fill(1.)).gaps(4., 4.).align(
                lince_content::style::Align::Start,
                lince_content::style::Align::Centre,
            ),
            Visual::NONE,
        )
    }
    /// A button of the Sand: the panels' button, 7 × 5 padding.
    pub(crate) fn button(
        w: &mut World,
        parent: NodeIdx,
        label: &str,
        f: impl Fn(&mut World) + 'static,
    ) -> NodeIdx {
        crate::parts::styled_button(w, parent, label, false, 14., [7., 5.], 30., f)
    }
    fn outputs(self: &Rc<Self>, w: &mut World, body: NodeIdx) {
        let row = Self::row(w, body);
        let p = self.clone();
        Self::button(w, row, "Copy native", move |w| {
            if let Ok(raw) = serde_json::to_string(&*p.data()) {
                w.copy_text(&format!("lince-drawing:{raw}"));
                w.set(p.status, "Native drawing copied".into());
            }
        });
        let p = self.clone();
        Self::button(w, row, "Copy to canvas", move |w| {
            (p.place)(w, (*p.data()).clone(), None)
        });
        let p = self.clone();
        Self::button(w, row, "Copy image", move |w| {
            let d = p.data();
            let s = p.status;
            w.job(
                move || raster::encode(&d, Format::Png),
                move |w, png| match png {
                    Ok(data) => {
                        w.copy_bytes("image/png", data.into());
                        w.set(s, "PNG copied".into());
                    }
                    Err(e) => w.set(s, e.into()),
                },
            );
        });
        for (name, kind) in [("PNG", Format::Png), ("WebP", Format::Webp)] {
            let p = self.clone();
            Self::button(w, row, &format!("Export {name}"), move |w| {
                p.export.set(Some(kind));
                w.pick_file(p.item, FileMode::Create, FileScope::File, false);
            });
        }
        let status = self.status;
        let n = w.bound_label(
            body,
            LayoutStyle::default().w(Sizing::Fill(1.)),
            look::text(crate::parts::CAPTION, look::INK),
            move |w| {
                let s = w.get(status);
                if s.is_empty() {
                    "Draw on the white surface. Native copies keep editable strokes.".into()
                } else {
                    s
                }
            },
        );
        w.semantics(
            n,
            Semantics {
                role: Role::Label,
                name: Some("Drawing".into()),
                live: Some(lince_content::rows::Live::Polite),
                ..Default::default()
            },
        );
        let picker = w.node(
            body,
            NodeKind::Box,
            LayoutStyle::column().w(Sizing::Fill(1.)).gap(4.),
            Visual::NONE,
        );
        if let Some(reg) = w.ext::<Registry>() {
            reg.destinations(w, row, picker, self.clone());
        }
        for (name, kind) in [
            ("native", Format::Drawing),
            ("PNG", Format::Png),
            ("WebP", Format::Webp),
        ] {
            let p = self.clone();
            Self::button(w, row, &format!("Insert {name}"), move |w| {
                p.insert(w, kind)
            });
        }
        let c = self.clone();
        w.on_shell(Rc::new(move |w, event| match event {
            ShellEvent::FileGranted { item, grants } if *item == c.item => {
                let (Some(kind), Some(g)) = (c.export.take(), grants.first()) else {
                    return;
                };
                if g.mode != FileMode::Create {
                    return;
                }
                let target = g.source.to_string();
                let d = c.data();
                let s = c.status;
                let item = c.item;
                w.job(
                    move || raster::encode(&d, kind),
                    move |w, result| {
                        if !w.items.contains_key(&item) {
                            return;
                        }
                        match result {
                            Ok(bytes) => {
                                let scope = w.kept_scope(item);
                                let id =
                                    w.within(scope, |w| w.save_file(&target, bytes.into(), None));
                                w.on_saved(id, move |w, out| {
                                    w.set(
                                        s,
                                        match out {
                                            SaveOutcome::Accepted { .. } => {
                                                "Drawing exported".into()
                                            }
                                            SaveOutcome::Changed(e)
                                            | SaveOutcome::Refused(e)
                                            | SaveOutcome::Failed(e) => e,
                                        },
                                    )
                                });
                            }
                            Err(e) => w.set(s, e.into()),
                        }
                    },
                );
            }
            ShellEvent::FileRefused { item, reason }
                if *item == c.item && c.export.take().is_some() =>
            {
                w.set(c.status, reason.clone().into())
            }
            _ => (),
        }));
    }
}
