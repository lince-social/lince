use super::{ui::*, *};

impl Studio {
    fn fold(
        self: &Rc<Self>,
        w: &mut World,
        root: NodeIdx,
        index: usize,
        name: &str,
        force: bool,
    ) -> bool {
        let expanded = force || !self.state.borrow().folded.contains(&index);
        let row = look::row(w, root, 6.);
        lince_controls::icon::chevron(w, row, expanded, look::MUTED);
        label(w, row, name);
        let s = self.clone();
        look::make_button(w, row, Some(name.into()), move |w| {
            let mut e = s.state.borrow_mut();
            if !e.folded.remove(&index) {
                e.folded.insert(index);
            }
            drop(e);
            s.repaint(w)
        });
        expanded
    }
    pub(super) fn rail(self: &Rc<Self>, w: &mut World, parent: NodeIdx) {
        let draft = self.state.borrow().draft.clone();
        let gallery = self.state.borrow().route == Route::Gallery;
        let top = look::wrap_row(w, parent);
        self.button(
            w,
            top,
            if gallery { "Generate" } else { "New seed" },
            move |s, w| {
                if gallery {
                    s.generate(w)
                } else {
                    let colors = palette(w);
                    s.start.set(0);
                    s.change(w, |d| d.fresh(&colors))
                }
            },
        );
        self.tab(w, top, "Randomize", draft.randomize, |s, w| {
            s.change(w, |d| d.randomize = !d.randomize)
        });
        self.icon(w, top, Icon::Reset, "Reset parameters", |s, w| {
            s.change(w, |d| {
                d.recipe.settings = Recipe::seeded(d.recipe.seed).settings;
                d.motion = Motion::new(d.recipe.seed)
            })
        });
        let rail = scroll(w, parent);
        w.share_scroll(Rc::as_ptr(self) as u64, rail);
        if self.fold(w, rail, 100, "Colors", false) {
            let line = look::wrap_row(w, rail);
            let a = self.clone();
            choice(
                w,
                line,
                "Number of colors",
                &["Auto", "1", "2", "3", "4", "5", "6", "7", "8"],
                if draft.auto {
                    0
                } else {
                    draft.recipe.colors.len()
                },
                move |w, i| {
                    a.change(w, |d| {
                        d.auto = i == 0;
                        if i != 0 {
                            d.recipe
                                .colors
                                .resize_with(i, || fastrand::u32(0..0x1000000));
                            d.motion.constrain(&d.recipe)
                        }
                    })
                },
            );
            let a = self.clone();
            choice(
                w,
                line,
                "Palette",
                &["Fixed", "Random", "Lince tokens"],
                draft.palette as usize,
                move |w, i| {
                    let colors = palette(w);
                    a.change(w, |d| {
                        d.palette = [Palette::Fixed, Palette::Random, Palette::Theme][i];
                        if i != 0 {
                            d.shuffle(&colors)
                        } else {
                            d.auto = false
                        }
                    })
                },
            );
            self.icon(w, line, Icon::Reset, "Shuffle colors", |s, w| {
                let colors = palette(w);
                s.change(w, |d| d.shuffle(&colors))
            });
            let line = look::wrap_row(w, rail);
            for (i, c) in draft.recipe.colors.iter().enumerate() {
                let s = self.clone();
                tint(
                    w,
                    line,
                    *c,
                    &format!("Color {} · #{c:06X}", i + 1),
                    move |w| s.navigate(w, Route::Color(i)),
                );
            }
        }
        if draft.recipe.live && self.fold(w, rail, 101, "Motion", false) {
            for (i, (title, value, max)) in [
                ("Max move", u32::from(draft.recipe.max_move), 200),
                ("Tick (ms)", draft.recipe.tick_ms, 3600000),
                ("Draw every (ms)", draft.recipe.draw_ms, 3600000),
            ]
            .into_iter()
            .enumerate()
            {
                let row = look::row(w, rail, 6.);
                label(w, row, title);
                gap(w, row);
                let field = look::input(
                    w,
                    row,
                    LayoutStyle::default().w(Sizing::Fixed(96.)),
                    title,
                    &value.to_string(),
                    7,
                );
                let s = self.clone();
                let save = move |w: &mut World| {
                    if let Ok(n) = look::field_text(w, field).parse::<u32>()
                        && n > 0
                        && n <= max
                    {
                        s.change(w, |d| {
                            match i {
                                0 => d.recipe.max_move = n as u8,
                                1 => d.recipe.tick_ms = n,
                                _ => d.recipe.draw_ms = n,
                            }
                            d.motion.constrain(&d.recipe)
                        })
                    } else {
                        s.message(w, format!("Use 1–{max}."))
                    }
                };
                look::on_submit(w, field, save.clone());
                icon_plain(w, row, Icon::Check, "Set timing", save);
            }
            ui::preferences(w, rail, self.item);
        }
        if !self.fold(w, rail, 102, "Weights", false) {
            return;
        }
        let e = self.state.borrow();
        let group = e.group;
        let search = look::input(
            w,
            rail,
            LayoutStyle::default().w(Sizing::Fill(1.)),
            "Find a slider",
            &e.filters,
            80,
        );
        let query = look::filter_text(w, search);
        let mut names = vec!["All groups"];
        names.extend(GROUPS);
        let s = self.clone();
        choice(
            w,
            rail,
            "Weight group",
            &names,
            group.map_or(0, |i| i + 1),
            move |w, i| {
                s.state.borrow_mut().group = i.checked_sub(1);
                s.repaint(w)
            },
        );
        drop(e);
        hint(w, rail, "− Suppress       0 Neutral       + Boost");
        let s = self.clone();
        let list = look::column(w, rail, 10.);
        w.effect(move |w| {
            let q = w.read(query);
            s.state.borrow_mut().filters = q.clone();
            let d = s.state.borrow().draft.clone();
            let count = d.recipe.colors.len();
            w.untrack(|w| {
                let slots = ORDER
                    .iter()
                    .copied()
                    .filter(|&i| {
                        let weight = &WEIGHTS[i];
                        weight.required <= count
                            && group.is_none_or(|g| weight.group == g)
                            && q.split_whitespace().all(|v| {
                                weight.label.to_lowercase().contains(v)
                                    || weight.key.contains(v)
                                    || GROUPS[weight.group].to_lowercase().contains(v)
                            })
                    })
                    .collect::<Vec<_>>();
                hint(
                    w,
                    list,
                    &format!(
                        "{} sliders   ·   {} locked",
                        slots.len(),
                        d.recipe.settings.iter().filter(|x| x.locked).count()
                    ),
                );
                if slots.is_empty() {
                    hint(
                        w,
                        list,
                        "No matching weights. Clear the filter or select another group.",
                    )
                }
                for (i, name) in GROUPS.into_iter().enumerate() {
                    let entries = slots
                        .iter()
                        .copied()
                        .filter(|&n| WEIGHTS[n].group == i)
                        .collect::<Vec<_>>();
                    if !entries.is_empty()
                        && s.fold(w, list, i, name, !q.is_empty() || group.is_some())
                    {
                        for n in entries {
                            s.weight(w, list, n)
                        }
                    }
                }
            })
        });
    }
    fn weight(self: &Rc<Self>, w: &mut World, col: NodeIdx, i: usize) {
        let value = self.state.borrow().draft.recipe.settings[i];
        let def = &WEIGHTS[i];
        let line = look::row(w, col, 2.);
        let name = label(w, line, def.label);
        if value.low != -100 || value.high != 100 {
            hint(w, line, &format!("{}…{}", value.low, value.high))
        }

        look::tip(w, name, def.help, true);
        let s = self.clone();
        let width = w.item_size(self.item)[0].clamp(340., 496.);
        let help = lince_controls::popup::side_panel_icon(
            w,
            line,
            Icon::Info,
            &format!("About {}", def.label),
            [width, 308.],
            Rc::new(move |w, _, body| s.compare(w, body, i, width)),
        );
        look::tip(w, help, def.help, true);
        gap(w, line);
        self.icon(
            w,
            line,
            Icon::Grow,
            &format!("{} range · {} to {}", def.label, value.low, value.high),
            move |s, w| s.navigate(w, Route::Range(i)),
        );
        let lock = self.icon(
            w,
            line,
            Icon::Pin,
            &format!(
                "{} {}",
                if value.locked { "Unlock" } else { "Lock" },
                def.label
            ),
            move |s, w| {
                s.change(w, |d| {
                    let v = &mut d.recipe.settings[i];
                    v.locked = !v.locked;
                    d.motion.targets[i] = None;
                })
            },
        );
        if value.locked {
            look::set_button_selected(w, lock, true)
        }
        let v = w.signal(value.value as f64);
        if value.low == value.high {
            hint(w, col, &format!("Fixed at {}", value.low));
            return;
        }
        let Some(track) = editable_slider(
            w,
            col,
            def.label,
            SliderDef::new(value.low as f64, value.high as f64, 1., 0, ""),
            v,
        ) else {
            return;
        };
        let s = self.clone();
        w.effect(move |w| {
            let new = w.get(v) as i8;
            w.untrack(|w| {
                let mut e = s.state.borrow_mut();
                let old = e.draft.recipe.settings[i].value;
                if old == new {
                    return;
                }
                let before = e.draft.clone();
                e.draft.recipe.settings[i].set(new);
                e.draft.motion.targets[i] = None;
                if e.sweep.is_none() {
                    e.remember(before)
                }
                drop(e);
                s.render(w);
            });
        });
        let s = self.clone();
        w.effect(move |w| {
            w.get(s.values);
            let e = s.state.borrow();
            let value = e.draft.recipe.settings[i].value as f64;
            if w.peek(v) != Some(value) {
                w.set(v, value)
            }
        });
        let h = w.rows.handlers.entry(track).or_default();
        if let Some((spec, old)) = h.value.take() {
            let s = self.clone();
            h.value = Some((
                spec,
                Rc::new(move |w, n, pos, phase| {
                    if phase == ValuePhase::Begin {
                        let (last, time) = s.last_click.replace((i, w.now_ns));
                        s.begin_sweep(w, i);
                        if last == i && w.now_ns.saturating_sub(time) < 350_000_000 {
                            s.last_click.set((usize::MAX, 0));
                            w.set(v, 0_i8.clamp(value.low, value.high) as f64);
                            return;
                        }
                    }
                    if s.last_click.get() != (usize::MAX, 0) {
                        old(w, n, pos, phase)
                    }
                    if phase == ValuePhase::End {
                        let s = s.clone();
                        w.after(1, move |w| {
                            if s.active(w) {
                                s.end_sweep(w, false)
                            }
                        });
                    }
                }),
            ));
        }
        if let Some(old) = h.key.take() {
            let s = self.clone();
            h.key = Some(Rc::new(move |w, n, k, repeat| {
                if matches!(
                    k,
                    keysym::LEFT
                        | keysym::RIGHT
                        | keysym::UP
                        | keysym::DOWN
                        | keysym::HOME
                        | keysym::END
                ) {
                    s.begin_sweep(w, i);
                    s.key_edit.set(Some(i))
                }
                old(w, n, k, repeat)
            }));
            let s = self.clone();
            h.key_release = Some(Rc::new(move |w, _, _| {
                if s.key_edit.get() == Some(i) {
                    s.end_sweep(w, false)
                }
            }));
        }
        let s = self.clone();
        let marks = look::column(w, col, 1.);
        w.effect(move |w| {
            w.get(s.prepared);
            let e = s.state.borrow();
            let Some(cache) = &e.sweep else { return };
            if cache.index != i {
                return;
            }
            let count = (value.high as i16 - value.low as i16 + 1) as usize;
            let mut colors = Vec::with_capacity(count * 4);
            for n in value.low..=value.high {
                let token = if cache.ready.contains_key(&n) {
                    look::INK
                } else {
                    look::BORDER
                };
                colors.extend(theme::literal(w, token).to_le_bytes());
            }
            let key = w.image_canvas([count as u32, 1]);
            w.image(
                marks,
                LayoutStyle::default()
                    .w(Sizing::Fill(1.))
                    .h(Sizing::Fixed(4.)),
                Visual::NONE,
                key,
                ImageFit::Fill,
            );
            w.set_image_pixels(key, [count as u32, 1], colors.into());
            hint(w, marks, &format!("{} / {count} ready", cache.ready.len()));
        });
    }
    pub(super) fn range(self: &Rc<Self>, w: &mut World, p: NodeIdx, i: usize) {
        let v = self.state.borrow().draft.recipe.settings[i];
        label(w, p, WEIGHTS[i].label);
        hint(
            w,
            p,
            "The thumb, live movement, shuffle and preview cache all use this interval.",
        );
        let low = look::field(w, p, "Minimum", &v.low.to_string(), 4);
        let high = look::field(w, p, "Maximum", &v.high.to_string(), 4);
        let save = move |s: &Rc<Self>, w: &mut World, a, b| {
            s.change(w, |d| {
                d.recipe.settings[i].range(a, b);
                d.motion.targets[i] = None;
                d.motion.constrain(&d.recipe);
            });
            s.navigate(w, Route::Edit)
        };
        let row = look::wrap_row(w, p);
        self.button(w, row, "Full range", move |s, w| save(s, w, -100, 100));
        self.action(w, row, "Set range", move |s, w| {
            let (Ok(a), Ok(b)) = (
                look::field_text(w, low).parse::<i8>(),
                look::field_text(w, high).parse::<i8>(),
            ) else {
                return s.message(w, "Use whole numbers between −100 and 100.");
            };
            if a < -100 || b > 100 || a > b {
                return s.message(w, "Use an ordered range between −100 and 100.");
            }
            save(s, w, a, b)
        });
    }
    pub(super) fn color(self: &Rc<Self>, w: &mut World, p: NodeIdx, i: usize) {
        let d = self.state.borrow().draft.clone();
        let [r, g, b] = lince_iridescence::rgb(if i == 8 {
            d.placement.eyes
        } else {
            d.recipe.colors[i]
        });
        let signal = w.signal([r, g, b, 255]);
        let name = if i == 8 { "Lynx eyes" } else { "Pigment" };
        let bar = look::wrap_row(w, p);
        label(w, bar, "Lince tokens");
        for c in palette(w) {
            let [r, g, b] = lince_iridescence::rgb(c);
            tint(w, bar, c, &format!("#{c:06X}"), move |w| {
                w.set(signal, [r, g, b, 255])
            });
        }
        lince_controls::colour::colour_picker(w, p, name, signal, false);
        let sample = look::row(w, p, 6.);
        let mut painter = lince_components::lynx::Painter::default();
        if i == 8 {
            painter.coat = self.workers.current_coat();
        }
        let painter = RefCell::new(painter);
        w.effect(move |w| {
            let [r, g, b, _] = w.get(signal);
            let mut d = d.clone();
            if i == 8 {
                let mut painter = painter.borrow_mut();
                painter.palette.accent = [r, g, b];
                if let Some(coat) = &mut painter.coat {
                    coat.eyes = [r, g, b];
                }
                let mut bytes = vec![0; 192 * 192 * 4];
                painter.preview(false, -0.22, 192, &mut bytes);
                let (_, key) = portraits::canvas(w, sample, 192., 192, 0.);
                w.set_image_pixels(key, [192; 2], bytes.into())
            } else {
                d.recipe.colors[i] = lince_iridescence::from_rgb([r, g, b]);
                thumbnail(w, sample, &d.recipe, 136., false)
            }
        });
        self.action(w, p, "Use color", move |s, w| {
            let [r, g, b, _] = w.peek(signal).unwrap();
            let c = lince_iridescence::from_rgb([r, g, b]);
            if i != 8
                && s.state
                    .borrow()
                    .draft
                    .recipe
                    .colors
                    .iter()
                    .enumerate()
                    .any(|(j, x)| j != i && *x == c)
            {
                return s.message(w, "That color is already in this palette.");
            }
            s.change(w, |d| {
                if i == 8 {
                    d.placement.eyes = c
                } else {
                    d.recipe.colors[i] = c;
                    d.palette = Palette::Fixed;
                    d.auto = false
                }
            });
            s.navigate(w, Route::Edit);
        });
    }
    fn compare(&self, w: &mut World, p: NodeIdx, i: usize, width: f32) {
        hint(w, p, WEIGHTS[i].help);
        let line = look::wrap_row(w, p);
        let side = ((width - 100.) / 3.).clamp(80., 256.);
        for n in [-100, 0, 100] {
            let mut r = self.state.borrow().draft.recipe.clone();
            r.settings[i].value = n;
            let col = w.node(
                line,
                NodeKind::Box,
                LayoutStyle::column().w(Sizing::Fixed(side)).gap(6.),
                Visual::NONE,
            );
            thumbnail(w, col, &r, side, false);
            label(w, col, &format!("{n:+}"));
        }
    }
}
