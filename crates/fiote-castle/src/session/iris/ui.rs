use super::*;
use lince_content::rows::ValueSpec;
use lince_content::style::{Align, rgba};
use lince_controls::dropdown::{self, DropdownDef};

pub(super) fn scroll(w: &mut World, parent: NodeIdx) -> NodeIdx {
    w.node(
        parent,
        NodeKind::Scroll,
        LayoutStyle::column()
            .w(Sizing::Fill(1.))
            .h(Sizing::Fill(1.))
            .gap(10.)
            .scroll_y(),
        Visual::NONE,
    )
}
pub(super) fn label(w: &mut World, parent: NodeIdx, s: &str) -> NodeIdx {
    look::label(w, parent, look::BODY, look::INK, s)
}
pub(super) fn hint(w: &mut World, parent: NodeIdx, s: &str) {
    look::paragraph(w, parent, look::SMALL, look::MUTED, s);
}
pub(super) fn gap(w: &mut World, parent: NodeIdx) {
    w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::default()
            .w(Sizing::Fill(1.))
            .h(Sizing::Fixed(1.)),
        Visual::NONE,
    );
}
pub(super) fn choice(
    w: &mut World,
    parent: NodeIdx,
    name: &str,
    options: &[&str],
    selected: usize,
    f: impl Fn(&mut World, usize) + 'static,
) {
    let options: Vec<Arc<str>> = options.iter().map(|x| Arc::from(*x)).collect();
    dropdown::dropdown(
        w,
        parent,
        DropdownDef {
            name,
            placeholder: name,
        },
        move |_| options.clone(),
        move |_| Some(selected),
        f,
    );
}
pub(super) fn tint(
    w: &mut World,
    parent: NodeIdx,
    color: u32,
    title: &str,
    f: impl Fn(&mut World) + 'static,
) {
    let [r, g, b] = lince_iridescence::rgb(color);
    let n = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::default().fixed(26., 24.),
        Visual {
            fill: rgba(r, g, b, 255),
            border: 1.,
            border_colour: look::BORDER,
            radius: 5.,
            ..Visual::NONE
        },
    );
    look::make_button(w, n, Some(title.into()), f);
    look::tip(w, n, title, false);
}
pub(super) fn palette(w: &mut World) -> Vec<u32> {
    let mut used = BTreeSet::new();
    [
        Token::Accent,
        Token::Warning,
        Token::Error,
        Token::ClockEvent,
        Token::ClockOverlap,
        Token::Connections,
        Token::Ink,
        Token::Surface,
        Token::TableGrid,
        Token::SandBackground,
    ]
    .into_iter()
    .map(|t| {
        let [r, g, b, _] = theme::literal(w, look::token(t)).to_le_bytes();
        lince_iridescence::from_rgb([r, g, b])
    })
    .filter(|c| used.insert(*c))
    .collect()
}
pub(super) fn preferences(w: &mut World, parent: NodeIdx, item: ItemId) {
    let Some(h) = w.ext::<Hub>() else { return };
    for (name, fast) in [
        ("Animate patterns", false),
        ("High-detail GPU animation", true),
    ] {
        let (read, write) = (h.clone(), h.clone());
        settings::parts::toggle(
            w,
            parent,
            name,
            move |w| {
                w.get(read.prefs);
                if fast {
                    read.library.borrow().expensive
                } else {
                    read.allowed(w)
                }
            },
            move |w| {
                let mut lib = write.library.borrow().clone();
                if fast {
                    lib.expensive = !lib.expensive
                } else {
                    lib.animate = Some(!write.allowed(w))
                }
                write.save(w, item, lib, |w, r| {
                    if let Err(e) = r {
                        w.notices.push(e)
                    }
                });
            },
        );
    }
    hint(
        w,
        parent,
        "On this device, live pictures and coats update every three seconds. High detail raises the limit to once per second and samples a larger coat.",
    );
}
impl Studio {
    pub(super) fn button(
        self: &Rc<Self>,
        w: &mut World,
        parent: NodeIdx,
        name: &str,
        f: impl Fn(&Rc<Self>, &mut World) + 'static,
    ) -> NodeIdx {
        let s = self.clone();
        look::button(w, parent, name, move |w| f(&s, w))
    }
    pub(super) fn action(
        self: &Rc<Self>,
        w: &mut World,
        parent: NodeIdx,
        name: &str,
        f: impl Fn(&Rc<Self>, &mut World) + 'static,
    ) -> NodeIdx {
        let s = self.clone();
        look::primary_button(w, parent, name, move |w| f(&s, w))
    }
    pub(super) fn icon(
        self: &Rc<Self>,
        w: &mut World,
        parent: NodeIdx,
        icon: Icon,
        name: &str,
        f: impl Fn(&Rc<Self>, &mut World) + 'static,
    ) -> NodeIdx {
        let s = self.clone();
        let n = icon_plain(w, parent, icon, name, move |w| f(&s, w));
        look::tip(w, n, name, false);
        n
    }
    pub(super) fn tab(
        self: &Rc<Self>,
        w: &mut World,
        parent: NodeIdx,
        title: &str,
        selected: bool,
        f: impl Fn(&Rc<Self>, &mut World) + 'static,
    ) {
        let s = self.clone();
        let n = plain(w, parent, title, move |w| f(&s, w));
        if selected {
            look::set_button_selected(w, n, true)
        }
    }
    pub(super) fn display(self: &Rc<Self>, w: &mut World, layers: NodeIdx, size: [f32; 2]) {
        let root = w.node(
            layers,
            NodeKind::Box,
            LayoutStyle::column()
                .w(Sizing::Fill(1.))
                .h(Sizing::Fill(1.))
                .gap(10.)
                .pad(14.)
                .clip(),
            look::sand_visual(),
        );
        let route = self.state.borrow().route;
        let head = look::wrap_row(w, root);
        let back = self.icon(w, head, Icon::Previous, "Back", |s, w| s.back(w));
        let title = match route {
            Route::Menu => "Profile picture",
            Route::Original => "Restore picture",
            Route::Library => "Presets",
            Route::Save => "Save preset",
            Route::Remove(_) => "Delete preset",
            Route::Rename(_) => "Rename preset",
            Route::Apply => "Apply pattern",
            Route::Help(_) => "Compare weight",
            Route::Range(_) => "Slider range",
            Route::Color(_) => "Choose color",
            Route::Review => "Review picture",
            Route::Camera => "Camera",
            Route::Inspect(..) => "Inspect pattern",
            _ => "Iridescence Generator",
        };
        settings::parts::title(w, head, title);
        if matches!(route, Route::Edit | Route::Gallery) {
            gap(w, head);
            if let Some(h) = w.ext::<Hub>() {
                let e = self.state.borrow();
                if !e.fiote
                    && e.actor != *h.owner.borrow()
                    && let Some(r) = h.current(&e.actor).portrait
                {
                    let title = format!("{} · {:08X}", e.name, r.seed);
                    self.button(w, head, "Copy", move |s, w| {
                        s.save_entry(w, title.clone(), r.clone(), None)
                    });
                }
            }
            self.icon(w, head, Icon::Store, "Presets", |s, w| {
                s.navigate(w, Route::Library)
            });
            self.icon(w, head, Icon::Save, "Save preset", |s, w| {
                s.navigate(w, Route::Save)
            });
            if route == Route::Edit {
                self.action(w, head, "Apply…", |s, w| s.navigate(w, Route::Apply));
            }
        }
        let note = self.note;
        look::status(w, root, "Picture status", move |w| w.get(note));
        let container = w.node(
            root,
            NodeKind::Box,
            LayoutStyle::row()
                .w(Sizing::Fill(1.))
                .h(Sizing::Fill(1.))
                .gap(14.)
                .clip(),
            Visual::NONE,
        );
        if matches!(route, Route::Edit | Route::Gallery) {
            let narrow = size[0] < 680.;
            let show = !narrow || self.state.borrow().rail;
            if show {
                let rail = w.node(
                    container,
                    NodeKind::Box,
                    LayoutStyle::column()
                        .w(if narrow {
                            Sizing::Fill(1.)
                        } else {
                            Sizing::Fixed(286.)
                        })
                        .h(Sizing::Fill(1.))
                        .pad(10.)
                        .gap(8.)
                        .clip(),
                    Visual {
                        fill: SIDE,
                        radius: 6.,
                        ..Visual::NONE
                    },
                );
                if narrow {
                    self.button(w, rail, "Show preview", |s, w| {
                        s.state.borrow_mut().rail = false;
                        s.repaint(w)
                    });
                }
                if route == Route::Edit && self.state.borrow().mapping {
                    let area = scroll(w, rail);
                    self.placement(w, area);
                    self.button(w, rail, "Done", |s, w| {
                        let mut e = s.state.borrow_mut();
                        e.mapping = false;
                        e.rail = false;
                        drop(e);
                        s.repaint(w)
                    });
                } else {
                    self.rail(w, rail);
                }
            }
            if !narrow || !show {
                let main = w.node(
                    container,
                    NodeKind::Box,
                    LayoutStyle::column()
                        .w(Sizing::Fill(1.))
                        .h(Sizing::Fill(1.))
                        .gap(12.)
                        .clip(),
                    Visual::NONE,
                );
                let row = look::wrap_row(w, main);
                if narrow {
                    self.icon(w, row, Icon::Sidebar, "Parameters", |s, w| {
                        s.state.borrow_mut().rail = true;
                        s.repaint(w)
                    });
                }
                self.tab(w, row, "Editor", route == Route::Edit, |s, w| {
                    s.navigate(w, Route::Edit)
                });
                self.tab(w, row, "Generations", route == Route::Gallery, |s, w| {
                    s.navigate(w, Route::Gallery);
                    if s.state.borrow().batches.is_empty() {
                        s.generate(w)
                    }
                });
                self.icon(w, row, Icon::Undo, "Undo · Ctrl+Z", |s, w| {
                    s.history(w, false)
                });
                self.icon(w, row, Icon::Redo, "Redo · Ctrl+Shift+Z", |s, w| {
                    s.history(w, true)
                });
                gap(w, row);
                let width = (size[0] - if narrow { 38. } else { 340. }).max(130.);
                if route == Route::Gallery {
                    self.gallery(w, main, width)
                } else {
                    let live = self.state.borrow().draft.recipe.live;
                    for (name, on) in [("Static", false), ("Live", true)] {
                        self.tab(w, row, name, live == on, move |s, w| {
                            s.sync_motion(w);
                            s.state.borrow_mut().playing = on;
                            s.start.set(0);
                            s.change(w, |d| d.recipe.live = on)
                        });
                    }
                    if live {
                        let playing = self.state.borrow().playing;
                        self.icon(
                            w,
                            row,
                            if playing { Icon::Stop } else { Icon::Play },
                            if playing { "Pause" } else { "Resume" },
                            |s, w| {
                                s.sync_motion(w);
                                let mut e = s.state.borrow_mut();
                                e.playing = !e.playing;
                                drop(e);
                                s.start.set(0);
                                s.repaint(w)
                            },
                        );
                    }
                    self.previews(w, main, width, size[1]);
                }
            }
        } else {
            let page = scroll(w, container);
            match route {
                Route::Menu => self.menu(w, page),
                Route::Apply => self.apply_page(w, page),
                Route::Color(i) => self.color(w, page, i),
                Route::Range(i) => self.range(w, page, i),
                Route::Help(i) => self.compare(w, page, i, size[0]),
                Route::Camera | Route::Review => self.media_page(w, page, route),
                Route::Inspect(b, i) => self.inspect(w, page, b, i, size),
                _ => self.library(w, page, route),
            }
        }
        w.set_focus(Some(back));
    }
    fn previews(self: &Rc<Self>, w: &mut World, body: NodeIdx, width: f32, height: f32) {
        let area = scroll(w, body);
        let (focus, mapping, fiote, lie, seed) = {
            let e = self.state.borrow();
            (e.focus, e.mapping, e.fiote, e.lie, e.draft.recipe.seed)
        };
        let pair = w.node(
            area,
            NodeKind::Box,
            LayoutStyle::row()
                .w(Sizing::Fill(1.))
                .gap(16.)
                .align(Align::Centre, Align::Start),
            Visual::NONE,
        );
        let side = ((width - if focus == Focus::Both { 16. } else { 0. })
            / if focus == Focus::Both { 2. } else { 1. })
        .min((height - 306.).max(188.))
        .clamp(88., 900.)
        .floor();
        let live = self.state.borrow().playing;
        let mut views = preview::Views {
            side: side as usize,
            ..Default::default()
        };
        for (kind, title) in [(Focus::Square, "Pattern"), (Focus::Lynx, "3D lynx")] {
            if focus != Focus::Both && focus != kind {
                continue;
            }
            let col = w.node(
                pair,
                NodeKind::Box,
                LayoutStyle::column().w(Sizing::Fixed(side)).gap(8.),
                Visual::NONE,
            );
            let bar = look::row(w, col, 3.);
            label(w, bar, title);
            gap(w, bar);
            if kind == Focus::Square && side >= 150. {
                let s = self.clone();
                let pick = lince_sync::chooser(
                    w,
                    self.item,
                    FileMode::Create,
                    FileScope::File,
                    move |w, key, _| {
                        s.sync_motion(w);
                        let recipe = s.state.borrow().draft.recipe.clone();
                        let state = s.clone();
                        state.message(w, "Rendering 1024 × 1024…");
                        request(
                            w,
                            s.item,
                            Request::Export {
                                key: key.into(),
                                recipe,
                            },
                            move |w, result| {
                                state.message(w, result.map_or_else(|e| e, |_| "PNG saved.".into()))
                            },
                        );
                    },
                );
                icon_plain(w, bar, Icon::Save, "Save PNG", pick);
            } else if kind == Focus::Lynx && !fiote && side >= 130. {
                let s = self.clone();
                let eyes = self.state.borrow().draft.placement.eyes;
                tint(w, bar, eyes, "Lynx eye color", move |w| {
                    s.navigate(w, Route::Color(8))
                });
            }
            self.icon(
                w,
                bar,
                if focus == Focus::Both {
                    Icon::Expand
                } else {
                    Icon::Collapse
                },
                if focus == Focus::Both {
                    "Expand preview"
                } else {
                    "Show both previews"
                },
                move |s, w| {
                    s.state.borrow_mut().focus = if focus == kind { Focus::Both } else { kind };
                    s.repaint(w)
                },
            );
            let key = portraits::Surface::new(w, views.side, live);
            let node = key.attach(w, col, side, 6.);
            views.previews.push((node, title));
            if kind == Focus::Square {
                views.square = Some(key);
                if mapping {
                    self.pointer(w, node, true)
                }
            } else {
                views.lynx = Some(key);
                self.pointer(w, node, false);
                let tools = look::wrap_row(w, col);
                for (icon, name, turn, zoom) in [
                    (Icon::Previous, "Turn left", -0.36, 1.),
                    (Icon::Next, "Turn right", 0.36, 1.),
                    (Icon::Minus, "Zoom out", 0., 0.83),
                    (Icon::Plus, "Zoom in", 0., 1.2),
                    (Icon::Recenter, "Reset view", 0., 0.),
                ] {
                    self.icon(w, tools, icon, name, move |s, w| {
                        let mut e = s.state.borrow_mut();
                        if zoom == 0. {
                            e.zoom = 1.;
                            e.angle = -0.78
                        } else {
                            e.zoom = (e.zoom * zoom).clamp(0.5, 3.);
                            e.angle += turn
                        }
                        drop(e);
                        s.render(w)
                    });
                }
                self.button(
                    w,
                    tools,
                    if lie { "Sit up" } else { "Lie down" },
                    move |s, w| {
                        s.state.borrow_mut().lie = !lie;
                        s.repaint(w)
                    },
                );
            }
        }
        let foot = look::wrap_row(w, area);
        let avatar = views
            .square
            .clone()
            .filter(|_| !mapping)
            .unwrap_or_else(|| portraits::Surface::new(w, views.side, live));
        for n in [64., 40., 28., 20.] {
            avatar.attach(w, foot, n, n / 2.);
        }
        views.avatar = Some(avatar);
        label(w, foot, "Seed");
        let seed_input = look::input(
            w,
            foot,
            LayoutStyle::default().w(Sizing::Fixed(106.)),
            "Hexadecimal seed",
            &format!("{seed:08X}"),
            8,
        );
        let s = self.clone();
        look::on_submit(w, seed_input, move |w| {
            let text = look::field_text(w, seed_input);
            if let Ok(seed) = u32::from_str_radix(&text, 16)
                && text.len() == 8
            {
                s.change(w, |d| {
                    d.recipe.seed = seed;
                    d.recipe.drift = 0.;
                    d.motion = Motion::new(seed)
                });
            } else {
                s.message(w, "Enter eight hexadecimal digits.")
            }
        });
        if !fiote {
            self.tab(w, foot, "Fit coat", mapping, move |s, w| {
                let mut e = s.state.borrow_mut();
                e.mapping = !mapping;
                e.focus = Focus::Both;
                if !mapping && w.item_size(s.item)[0] < 680. {
                    e.rail = true;
                }
                drop(e);
                s.repaint(w)
            });
        }
        let s = self.clone();
        look::status(w, area, "Playback", move |w| {
            w.get(s.values);
            let e = s.state.borrow();
            let d = &e.draft;
            let mut note = format!(
                "{}  ·  {:08X} + {:.3}",
                lince_iridescence::backend(),
                d.recipe.seed,
                d.recipe.drift
            );
            if d.recipe.live {
                note += &format!(
                    "  ·  {}  ·  {} moving",
                    if e.playing { "Playing" } else { "Paused" },
                    d.motion.active()
                );
                for (i, t) in d
                    .motion
                    .targets
                    .iter()
                    .enumerate()
                    .filter_map(|(i, t)| t.map(|t| (i, t)))
                    .take(3)
                {
                    note += &format!(
                        "  ·  {} {} → {t}",
                        WEIGHTS[i].label, d.recipe.settings[i].value
                    )
                }
            }
            note.into()
        });
        self.canvases.replace(Some(views));
        self.start.set(0);
        self.render(w);
    }
    fn pointer(self: &Rc<Self>, w: &mut World, node: NodeIdx, fit: bool) {
        let s = self.clone();
        let anchor = Rc::new(RefCell::new(None::<([f32; 2], Draft, f32)>));
        let h = w.rows.handlers.entry(node).or_default();
        h.focusable = true;
        h.tooltip = Some(
            if fit {
                "Drag the outline to place the coat"
            } else {
                "Drag to rotate the lynx"
            }
            .into(),
        );
        h.value = Some((
            ValueSpec {
                axes: [true, fit],
                steps: [800, 800],
                thumb: None,
            },
            Rc::new(move |w, _, position, phase| {
                let mut e = s.state.borrow_mut();
                if phase == ValuePhase::Begin {
                    if fit {
                        e.placing = Some(e.draft.clone())
                    }
                    anchor.replace(Some((position, e.draft.clone(), e.angle)));
                }
                if let Some((start, before, yaw)) = &*anchor.borrow() {
                    let dx = position[0] - start[0];
                    let dy = position[1] - start[1];
                    if fit {
                        let p = &mut e.draft.placement;
                        p.x = (before.placement.x + (dx * 200.).round() as i16).clamp(-100, 100);
                        p.y = (before.placement.y + (dy * 200.).round() as i16).clamp(-100, 100);
                        if phase == ValuePhase::End {
                            e.placing = None;
                            e.remember(before.clone());
                        }
                    } else {
                        e.angle = yaw + dx * std::f32::consts::TAU
                    }
                }
                drop(e);
                if fit && phase == ValuePhase::End {
                    s.repaint(w)
                } else {
                    s.render(w)
                }
            }),
        ));
        if !fit {
            let s = self.clone();
            h.key = Some(Rc::new(move |w, _, k, _| {
                let mut e = s.state.borrow_mut();
                match k {
                    keysym::LEFT => e.angle -= 0.2,
                    keysym::RIGHT => e.angle += 0.2,
                    keysym::HOME => {
                        e.angle = -0.78;
                        e.zoom = 1.
                    }
                    _ => return false,
                }
                drop(e);
                s.render(w);
                true
            }));
        }
        w.hit_dirty.insert(self.item);
    }
    fn placement(self: &Rc<Self>, w: &mut World, parent: NodeIdx) {
        let p = self.state.borrow().draft.placement.clone();
        let line = look::wrap_row(w, parent);
        label(w, line, "Coat placement");
        self.icon(w, line, Icon::Reset, "Reset placement", |s, w| {
            s.change(w, |d| {
                d.placement = Placement {
                    eyes: d.placement.eyes,
                    ..Placement::default()
                }
            })
        });
        hint(
            w,
            parent,
            "Drag the outline over the square. Scale changes how much of the pattern fits the body. The coat is sampled at finer detail inside the outline.",
        );
        for (i, (name, lo, hi, current)) in [
            ("Horizontal", -100, 100, p.x),
            ("Vertical", -100, 100, p.y),
            ("Scale", 5, 250, p.scale as i16),
            ("Rotation", -180, 180, p.angle),
        ]
        .into_iter()
        .enumerate()
        {
            label(w, parent, name);
            let row = look::row(w, parent, 10.);
            let value = w.signal(current as f64);
            let Some(node) = editable_slider(
                w,
                row,
                name,
                SliderDef::new(lo as f64, hi as f64, 1., 0, ""),
                value,
            ) else {
                continue;
            };
            let s = self.clone();
            let a = self.clone();
            let h = w.rows.handlers.entry(node).or_default();
            if let Some((spec, old)) = h.value.take() {
                h.value = Some((
                    spec,
                    Rc::new(move |w, n, pos, phase| {
                        if phase == ValuePhase::Begin {
                            let mut e = a.state.borrow_mut();
                            e.placing = Some(e.draft.clone());
                        }
                        old(w, n, pos, phase);
                        if phase == ValuePhase::End {
                            let a = a.clone();
                            w.after(1, move |w| {
                                let mut e = a.state.borrow_mut();
                                if let Some(saved) = e.placing.take() {
                                    e.remember(saved);
                                    drop(e);
                                    a.render(w)
                                }
                            });
                        }
                    }),
                ))
            }
            w.effect(move |w| {
                let n = w.get(value) as i16;
                let mut e = s.state.borrow_mut();
                let before = e.draft.clone();
                let p = &mut e.draft.placement;
                match i {
                    0 => p.x = n,
                    1 => p.y = n,
                    2 => p.scale = n as u16,
                    _ => p.angle = n,
                }
                if e.draft == before {
                    return;
                }
                if e.placing.is_none() {
                    e.remember(before)
                }
                drop(e);
                w.untrack(|w| s.render(w))
            });
        }
    }
}
