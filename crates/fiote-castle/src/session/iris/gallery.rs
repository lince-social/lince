use super::{ui::*, *};
use lince_content::rows::ValueSpec;
pub(super) struct Batch {
    number: usize,
    base: Draft,
    photos: Vec<Recipe>,
    ready: Vec<Option<Arc<[u8]>>>,
    stopped: bool,
    expanded: bool,
    from: Option<usize>,
}
impl Edit {
    pub(super) fn history(&mut self, redo: bool) {
        self.loop_ms = None;
        self.page = 0;
        if redo {
            if let Some(batch) = self.undone.pop() {
                self.batches.push_front(batch)
            }
        } else if let Some(batch) = self.batches.pop_front() {
            self.undone.push(batch)
        }
    }
}
const EDGE: usize = 188;
const WINDOW: usize = 320;
fn window(batches: &VecDeque<Batch>, at: usize) -> std::ops::Range<usize> {
    let mut end = at;
    let mut total = 0;
    for b in batches.iter().skip(at) {
        total += b.photos.len();
        if total > WINDOW {
            break;
        }
        end += 1
    }
    at..end
}
impl Studio {
    pub(super) fn generate(self: &Rc<Self>, w: &mut World) {
        let tokens = palette(w);
        let mut e = self.state.borrow_mut();
        let mut draft = e.draft.clone();
        let photos = (0..e.count)
            .map(|i| {
                draft.fresh(&tokens);
                if e.keep
                    && let Some(old) = e.batches.front().and_then(|b| b.photos.get(i))
                {
                    draft.recipe.seed = old.seed;
                    draft.recipe.colors = old.colors.clone();
                }
                draft.recipe.clone()
            })
            .collect::<Vec<_>>();
        let batch = Batch {
            number: e.next_batch,
            base: e.draft.clone(),
            ready: vec![None; e.count],
            photos,
            stopped: false,
            expanded: false,
            from: e.origin,
        };
        e.next_batch += 1;
        e.undone.clear();
        e.batches.push_front(batch);
        e.page = 0;
        let kept = window(&e.batches, 0);
        for b in e.batches.iter_mut().skip(kept.end) {
            b.ready.fill(None)
        }
        drop(e);
        self.repaint(w);
    }
    pub(super) fn gallery(self: &Rc<Self>, w: &mut World, main: NodeIdx, width: f32) {
        let line = look::wrap_row(w, main);
        let e = self.state.borrow();
        let (n, keep, repeat) = (e.count, e.keep, e.loop_ms);
        drop(e);
        self.icon(w, line, Icon::Minus, "Fewer pictures", move |s, w| {
            s.state.borrow_mut().count = n.saturating_sub(1).max(1);
            s.repaint(w)
        });
        let count = look::input(
            w,
            line,
            LayoutStyle::default().w(Sizing::Fixed(64.)),
            "Batch size",
            &n.to_string(),
            4,
        );
        self.icon(w, line, Icon::Plus, "More pictures", move |s, w| {
            s.state.borrow_mut().count = (n + 1).min(256);
            s.repaint(w)
        });
        let s = self.clone();
        let run = move |w: &mut World| {
            let Ok(n) = look::field_text(w, count).parse::<usize>() else {
                return s.message(w, "Enter a batch size.");
            };
            if !(1..=256).contains(&n) {
                return s.message(w, "Choose 1–256 pictures.");
            }
            s.state.borrow_mut().count = n;
            s.generate(w)
        };
        look::on_submit(w, count, run.clone());
        look::primary_button(w, line, "Generate", run);
        self.tab(w, line, "Keep seeds", keep, move |s, w| {
            s.state.borrow_mut().keep = !keep;
            s.repaint(w)
        });
        let s = self.clone();
        let times = [
            None,
            Some(0),
            Some(250),
            Some(500),
            Some(1000),
            Some(2000),
            Some(5000),
            Some(10000),
            Some(30000),
        ];
        choice(
            w,
            line,
            "Loop interval",
            &[
                "Loop off",
                "Immediate",
                "0.25 s",
                "0.5 s",
                "1 s",
                "2 s",
                "5 s",
                "10 s",
                "30 s",
            ],
            times.iter().position(|t| *t == repeat).unwrap_or(0),
            move |w, i| {
                s.state.borrow_mut().loop_ms = times[i];
                s.repaint(w)
            },
        );
        let page = scroll(w, main);
        let draft = portraits::Surface::new(w, 112, false);
        let line = look::wrap_row(w, page);
        draft.attach(w, line, 112., 6.);
        self.canvases.replace(Some(preview::Views {
            square: Some(draft),
            side: 112,
            ..Default::default()
        }));
        self.render(w);
        let source = self.state.borrow().origin;
        if let Some(x) = source {
            label(w, line, &format!("Editing from batch {x}"));
            self.button(w, line, "Return to current settings", |s, w| {
                let mut e = s.state.borrow_mut();
                e.origin = None;
                if let Some(saved) = e.restore.take() {
                    let before = std::mem::replace(&mut e.draft, saved);
                    e.remember(before);
                }
                drop(e);
                s.repaint(w)
            });
        } else {
            hint(
                w,
                line,
                "Draft · Adjust weights here. Generate adds a new batch.",
            )
        }
        let range = {
            let e = self.state.borrow();
            window(&e.batches, e.page)
        };
        if range.start != 0 {
            self.button(w, line, "Newer batches", |s, w| s.jump(w, 0));
        }
        if range.end < self.state.borrow().batches.len() {
            let next = range.end;
            self.button(w, line, "Older batches", move |s, w| s.jump(w, next));
        }
        let token = self.gallery.get() + 1;
        self.gallery.set(token);
        let mut queue = VecDeque::new();
        let mut first = None;
        let e = self.state.borrow();
        let columns = ((width + 10.) / 156.).floor().max(1.) as usize;
        let side = ((width - 12. * (columns - 1) as f32) / columns as f32)
            .min(220.)
            .floor();
        if e.batches.is_empty() {
            hint(w, page, "Generate a batch to explore patterns.")
        }
        for b in range {
            let batch = &e.batches[b];
            let head = look::wrap_row(w, page);
            if b == 0 {
                first = Some(head)
            }
            let changed = batch
                .base
                .recipe
                .settings
                .iter()
                .zip(&WEIGHTS)
                .filter(|(s, m)| s.value != m.initial)
                .count();
            let title = format!(
                "Batch {}{} · {} colors · {changed} edits",
                batch.number,
                batch.from.map(|x| format!(" from {x}")).unwrap_or_default(),
                batch.base.recipe.colors.len()
            );
            self.tab(w, head, &title, batch.expanded, move |s, w| {
                let mut e = s.state.borrow_mut();
                let batch = &mut e.batches[b];
                batch.expanded = !batch.expanded;
                e.loop_ms = None;
                drop(e);
                s.repaint(w)
            });
            let ready = batch.ready.iter().flatten().count();
            let progress = label(w, head, &format!("{ready} / {}", batch.photos.len()));
            if ready != batch.photos.len() && !batch.stopped {
                self.button(w, head, "Stop", move |s, w| {
                    let mut e = s.state.borrow_mut();
                    e.loop_ms = None;
                    e.batches[b].stopped = true;
                    drop(e);
                    s.repaint(w)
                });
            }
            self.button(w, head, "Reuse settings", move |s, w| {
                let mut e = s.state.borrow_mut();
                if e.restore.is_none() {
                    e.restore = Some(e.draft.clone())
                }
                let mut d = e.batches[b].base.clone();
                std::mem::swap(&mut e.draft, &mut d);
                e.remember(d);
                e.origin = Some(e.batches[b].number);
                e.loop_ms = None;
                drop(e);
                s.repaint(w)
            });
            if batch.expanded {
                let base = &batch.base.recipe;
                hint(
                    w,
                    page,
                    &base
                        .settings
                        .iter()
                        .zip(&WEIGHTS)
                        .filter(|(s, m)| s.value != m.initial || s.locked)
                        .map(|(s, m)| {
                            format!(
                                "{} {:+}{}",
                                m.label,
                                s.value,
                                if s.locked { " locked" } else { "" }
                            )
                        })
                        .collect::<Vec<_>>()
                        .join(" · "),
                );
            }
            let grid = w.node(
                page,
                NodeKind::Box,
                LayoutStyle::wrap().w(Sizing::Fill(1.)).gaps(10., 10.),
                Visual::NONE,
            );
            for (i, r) in batch.photos.iter().enumerate() {
                let box_ = w.node(
                    grid,
                    NodeKind::Box,
                    LayoutStyle::column().w(Sizing::Fixed(side)).gap(3.),
                    Visual::NONE,
                );
                let (_, key) = portraits::canvas(w, box_, side, EDGE, 6.);
                let label_ = format!("Inspect batch {} picture {}", batch.number, i + 1);
                let s = self.clone();
                look::make_button(w, box_, Some(label_.into()), move |w| {
                    if s.state.borrow().batches[b].ready[i].is_some() {
                        s.navigate(w, Route::Inspect(b, i))
                    }
                });
                let mut colors = Vec::new();
                for &c in &r.colors {
                    let [x, y, z] = lince_iridescence::rgb(c);
                    colors.extend([x, y, z, 255])
                }
                let size = [r.colors.len() as u32, 1];
                let strip = w.image_canvas(size);
                w.image(
                    box_,
                    LayoutStyle::default().fixed(side, 4.),
                    Visual::NONE,
                    strip,
                    ImageFit::Fill,
                );
                w.set_image_pixels(strip, size, colors.into());
                if let Some(pixels) = &batch.ready[i] {
                    w.set_image_pixels(key, [EDGE as u32; 2], pixels.clone())
                } else if !batch.stopped {
                    queue.push_back((b, i, key, progress));
                }
            }
        }
        drop(e);
        self.next(w, token, first, queue)
    }
    fn jump(&self, w: &mut World, to: usize) {
        let mut e = self.state.borrow_mut();
        e.page = to;
        e.loop_ms = None;
        let keep = window(&e.batches, to);
        for (i, b) in e.batches.iter_mut().enumerate() {
            if !keep.contains(&i) {
                b.ready.fill(None)
            }
        }
        drop(e);
        self.repaint(w)
    }
    fn next(
        self: &Rc<Self>,
        w: &mut World,
        token: u64,
        first: Option<NodeIdx>,
        mut queue: VecDeque<(usize, usize, ImageKey, NodeIdx)>,
    ) {
        if !self.active(w)
            || token != self.gallery.get()
            || self.state.borrow().route != Route::Gallery
        {
            return;
        }
        if w.item_demand(self.item).0 != lince_content::vocab::Lod::Live {
            let s = self.clone();
            w.after(750000000, move |w| s.next(w, token, first, queue));
            return;
        }
        let Some((b, i, key, progress)) = queue.pop_front() else {
            let delay = self.state.borrow().loop_ms;
            if let Some(ms) = delay
                && let Some(node) = first
            {
                let s = self.clone();
                w.after(ms.max(16) * 1_000_000, move |w| {
                    if !s.active(w)
                        || s.gallery.get() != token
                        || s.state.borrow().loop_ms.is_none()
                    {
                        return;
                    }
                    if s.state.borrow().route != Route::Gallery {
                        return;
                    }
                    if portraits::visible(w, node)
                        && s.state.borrow().sweep.is_none()
                        && w.item_demand(s.item).0 == lince_content::vocab::Lod::Live
                    {
                        s.generate(w)
                    } else {
                        w.after(400000000, move |w| s.next(w, token, first, VecDeque::new()));
                    }
                });
            }
            return;
        };
        let f = self.state.borrow().batches[b].photos[i].frame();
        let s = self.clone();
        w.job(
            move || render(&f, &PixelMap::Square(EDGE)),
            move |w, pixels| {
                if !s.active(w)
                    || s.gallery.get() != token
                    || s.state.borrow().route != Route::Gallery
                    || !w.rows.is_live(progress)
                {
                    return;
                }
                let mut e = s.state.borrow_mut();
                let batch = &mut e.batches[b];
                batch.ready[i] = Some(pixels.clone());
                w.set_image_pixels(key, [EDGE as u32; 2], pixels);
                w.set_text(
                    progress,
                    format!(
                        "{} / {}",
                        batch.ready.iter().flatten().count(),
                        batch.photos.len()
                    )
                    .into(),
                );
                drop(e);
                s.next(w, token, first, queue)
            },
        );
    }
    pub(super) fn browse(&self, w: &mut World, b: usize, index: usize, forward: bool) {
        let e = self.state.borrow();
        let batch = &e.batches[b];
        let len = batch.photos.len();
        let next = (1..=len)
            .map(|k| (index + if forward { k } else { len - k }) % len)
            .find(|i| batch.ready[*i].is_some());
        drop(e);
        if let Some(i) = next {
            self.navigate(w, Route::Inspect(b, i))
        }
    }
    pub(super) fn inspect(
        self: &Rc<Self>,
        w: &mut World,
        page: NodeIdx,
        b: usize,
        i: usize,
        size: [f32; 2],
    ) {
        let e = self.state.borrow();
        let batch = &e.batches[b];
        let r = batch.photos[i].clone();
        let bar = look::wrap_row(w, page);
        self.icon(w, bar, Icon::Previous, "Previous photo", move |s, w| {
            s.browse(w, b, i, false)
        });
        label(
            w,
            bar,
            &format!(
                "Batch {} · {} / {} · {:08X}",
                batch.number,
                i + 1,
                batch.photos.len(),
                r.seed
            ),
        );
        self.icon(w, bar, Icon::Next, "Next photo", move |s, w| {
            s.browse(w, b, i, true)
        });
        for (title, route) in [
            ("Edit", Route::Edit),
            ("Save preset", Route::Save),
            ("Apply…", Route::Apply),
        ] {
            self.button(w, bar, title, move |s, w| {
                let mut e = s.state.borrow_mut();
                let before = e.draft.clone();
                let recipe = e.batches[b].photos[i].clone();
                if e.restore.is_none() {
                    e.restore = Some(before.clone())
                }
                e.origin = Some(e.batches[b].number);
                e.draft = Draft::new(recipe, before.placement.clone());
                e.playing = false;
                e.remember(before);
                drop(e);
                s.navigate(w, route);
            });
        }
        let colors = r.colors.clone();
        self.button(w, bar, "Use colors", move |s, w| {
            s.change(w, |d| {
                d.recipe.colors = colors.clone();
                d.auto = false;
                d.palette = Palette::Fixed
            });
            s.navigate(w, Route::Edit)
        });
        let settings = r.clone();
        self.button(w, bar, "Use settings and colors", move |s, w| {
            s.change(w, |d| {
                d.recipe = Recipe {
                    seed: d.recipe.seed,
                    drift: d.recipe.drift,
                    ..settings.clone()
                };
                d.motion = Motion::new(d.recipe.seed);
                d.auto = false;
                d.palette = Palette::Fixed
            });
            s.navigate(w, Route::Edit)
        });
        let export = r.clone();
        let s = self.clone();
        lince_sync::picker(
            w,
            bar,
            "Save PNG",
            self.item,
            FileMode::Create,
            FileScope::File,
            move |w, key, _| {
                let a = s.clone();
                request(
                    w,
                    s.item,
                    Request::Export {
                        key: key.into(),
                        recipe: export.clone(),
                    },
                    move |w, r| a.message(w, r.map_or_else(|e| e, |_| "PNG saved.".into())),
                );
            },
        );
        let side = (size[0] - 60.)
            .min((size[1] - 256.).max(240.))
            .clamp(128., 1024.);
        let node = w.node(
            page,
            NodeKind::Box,
            LayoutStyle {
                dir: lince_content::style::Dir::Free,
                ..LayoutStyle::default().fixed(side, side).clip()
            },
            Visual::NONE,
        );
        let (_, key) = portraits::canvas(w, node, side, 1024, 6.);
        w.semantics(
            node,
            Semantics {
                role: Role::Image,
                name: Some("Probe the pattern".into()),
                ..Default::default()
            },
        );
        let f = r.frame();
        w.job(
            move || render(&f, &PixelMap::Square(1024)),
            move |w, bytes| w.set_image_pixels(key, [1024; 2], bytes),
        );
        let coord = w.signal(e.inspect);
        drop(e);
        let h = w.rows.handlers.entry(node).or_default();
        h.focusable = true;
        h.value = Some((
            ValueSpec {
                axes: [true, true],
                steps: [1024, 1024],
                thumb: None,
            },
            Rc::new(move |w, n, uv, _| {
                w.set_focus(Some(n));
                w.set(coord, uv)
            }),
        ));
        h.key_mods = Some(Rc::new(move |w, _, k, mods, _| {
            let (axis, sign) = match k {
                keysym::LEFT => (0, -1.),
                keysym::RIGHT => (0, 1.),
                keysym::UP => (1, -1.),
                keysym::DOWN => (1, 1.),
                _ => return false,
            };
            let mut uv = w.get(coord);
            uv[axis] = (uv[axis]
                + sign
                    * if mods.has(Mods::SHIFT) {
                        0.05
                    } else {
                        1. / 1024.
                    })
            .clamp(0., 1.);
            w.set(coord, uv);
            true
        }));
        let crops = look::wrap_row(w, page);
        for size in [64., 40., 28., 20.] {
            thumbnail(w, crops, &r, size, true)
        }
        let summary = look::column(w, page, 6.);
        let mark = w.node(
            node,
            NodeKind::Box,
            LayoutStyle::default().fixed(12., 12.),
            Visual {
                border: 2.,
                border_colour: look::INK,
                radius: 6.,
                ..Visual::NONE
            },
        );
        let open = w.signal(false);
        let row = look::wrap_row(w, page);
        look::button(w, row, "Wave strengths", move |w| {
            let old = w.peek(open).unwrap_or(false);
            w.set(open, !old)
        });
        let readings = look::column(w, page, 5.);
        let s = self.clone();
        w.effect(move |w| {
            let uv = w.get(coord);
            s.state.borrow_mut().inspect = uv;
            w.set_layout(
                mark,
                LayoutStyle {
                    free_pos: uv.map(|v| (v * side - 6.).clamp(0., side - 12.)),
                    ..LayoutStyle::default().fixed(12., 12.)
                },
            );
            let result = lince_iridescence::probe(
                &r.frame(),
                uv.map(|v| ((v * 1024.).floor().min(1023.) + 0.5) / 1024.),
            );
            let [red, g, b, _] = result.rgb;
            label(
                w,
                summary,
                &format!("({:.3}, {:.3}) · #{red:02X}{g:02X}{b:02X}", uv[0], uv[1]),
            );
            hint(
                w,
                summary,
                &r.colors
                    .iter()
                    .enumerate()
                    .map(|(i, c)| format!("#{c:06X} {:.1}%", 100. * result.shares[i]))
                    .collect::<Vec<_>>()
                    .join("   "),
            );
            if !w.get(open) {
                return;
            }
            for i in ORDER {
                if WEIGHTS[i].required > r.colors.len() {
                    continue;
                }
                let n = look::paragraph(
                    w,
                    readings,
                    look::SMALL,
                    look::INK,
                    &format!(
                        "{}   {:+}   ·  draw {:.2}%   ·  base {:+.2}%   ·  local {:+.2}%",
                        WEIGHTS[i].label,
                        r.settings[i].value,
                        result.draws[i] * 100.,
                        result.strengths[i] * 100.,
                        result.local[i] * 100.
                    ),
                );
                look::tip(w, n, WEIGHTS[i].help, false);
                let value = result.local[i];
                let track = w.node(
                    readings,
                    NodeKind::Box,
                    LayoutStyle {
                        dir: lince_content::style::Dir::Free,
                        ..LayoutStyle::default().fixed(144., 4.)
                    },
                    Visual {
                        fill: look::BORDER,
                        ..Visual::NONE
                    },
                );
                let length = 70. * value.abs().min(1.);
                w.node(
                    track,
                    NodeKind::Box,
                    LayoutStyle {
                        free_pos: [if value < 0. { 72. - length } else { 72. }, 0.],
                        ..LayoutStyle::default().fixed(length.max(0.1), 4.)
                    },
                    Visual {
                        fill: look::token(if value < 0. {
                            Token::Warning
                        } else {
                            Token::Accent
                        }),
                        ..Visual::NONE
                    },
                );
            }
        });
    }
}
