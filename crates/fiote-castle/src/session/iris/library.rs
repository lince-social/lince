use super::{ui::*, *};

impl Studio {
    pub(super) fn menu(self: &Rc<Self>, w: &mut World, p: NodeIdx) {
        let Some(h) = w.ext::<Hub>() else { return };
        let e = self.state.borrow();
        let actor = h.current(&e.actor);
        settings::parts::title(w, p, &e.name);
        if let Some(r) = &actor.portrait {
            thumbnail(w, p, r, 160., true)
        } else if let Some(bytes) = h.media.borrow().get(&e.actor).cloned() {
            media::show(w, p, 160., bytes, false)
        } else {
            faces::face(w, p, &e.actor, &e.name, "", 0, e.fiote, 96.);
        }
        let tools = look::wrap_row(w, p);
        if !e.fiote {
            self.button(w, tools, "Camera", |s, w| s.navigate(w, Route::Camera));
            let s = self.clone();
            lince_sync::picker(
                w,
                tools,
                "Choose file…",
                self.item,
                FileMode::Read,
                FileScope::File,
                move |w, key, _| s.file(w, key),
            );
        }
        self.action(w, tools, "Iridescence Generator", |s, w| {
            s.navigate(w, Route::Edit)
        });
        if let Some(recipe) = actor.portrait {
            if e.fiote {
                self.button(w, tools, "Use original picture…", |s, w| {
                    s.navigate(w, Route::Original)
                });
            }
            let title = format!("{} · {:08X}", e.name, recipe.seed);
            self.button(w, tools, "Copy", move |s, w| {
                s.save_entry(w, title.clone(), recipe.clone(), None)
            });
        }
        if !e.fiote {
            self.button(w, tools, "My lynx", |s, w| {
                s.launch(w, "", "My lynx", false, true)
            });
        }
    }
    pub(super) fn apply_page(self: &Rc<Self>, w: &mut World, p: NodeIdx) {
        let e = self.state.borrow();
        let r = &e.draft.recipe;
        let row = look::wrap_row(w, p);
        thumbnail(w, row, r, 170., true);
        let details = look::column(w, row, 6.);
        label(
            w,
            details,
            &format!(
                "Seed {:08X}  ·  {} colors  ·  {} locked",
                r.seed,
                r.colors.len(),
                r.settings.iter().filter(|s| s.locked).count()
            ),
        );
        let swatches = look::wrap_row(w, details);
        for (i, c) in r.colors.iter().enumerate() {
            let s = self.clone();
            tint(w, swatches, *c, &format!("#{c:06X}"), move |w| {
                s.navigate(w, Route::Color(i))
            })
        }
        if e.fiote {
            label(w, p, &format!("Apply to {}’s profile picture", e.name));
        } else {
            let targets = look::wrap_row(w, p);
            for (title, dest) in [
                ("Profile picture", Destination::Profile),
                ("Lynx", Destination::Lynx),
                ("Both", Destination::Both),
            ] {
                self.tab(w, targets, title, e.destination == dest, move |s, w| {
                    s.state.borrow_mut().destination = dest;
                    s.repaint(w)
                });
            }
            if e.destination != Destination::Profile {
                let placement = &e.draft.placement;
                hint(
                    w,
                    p,
                    &format!(
                        "Eyes #{:06X} · scale {}% · {}° · offset {}, {}",
                        placement.eyes, placement.scale, placement.angle, placement.x, placement.y
                    ),
                );
            }
        }
        let modes = look::wrap_row(w, p);
        for (name, mode) in [("Static", false), ("Live · slow", true)] {
            self.tab(w, modes, name, r.live == mode, move |s, w| {
                s.change(w, |d| d.recipe.live = mode)
            });
        }
        hint(
            w,
            p,
            "Live pictures advance one point per second. Viewers choose their own rendering budget.",
        );
        let buttons = look::wrap_row(w, p);
        self.button(w, buttons, "Cancel", |s, w| s.back(w));
        self.action(w, buttons, "Apply", |s, w| s.apply(w));
    }
    fn apply(self: &Rc<Self>, w: &mut World) {
        let Some(h) = w.ext::<Hub>() else { return };
        let e = self.state.borrow();
        let owner = h.owner.borrow().clone();
        let target = e.target(&owner);
        let mut value = h.current(&target);
        let r = e.draft.recipe.clone().applied();
        if e.fiote || e.destination != Destination::Lynx {
            value.portrait = Some(r.clone())
        }
        if !e.fiote && e.destination != Destination::Profile {
            value.coat = Some(r);
            value.placement = e.draft.placement.clone()
        }
        drop(e);
        self.send(
            w,
            Request::Apply {
                owner,
                target,
                value,
            },
        );
    }
    pub(super) fn send(self: &Rc<Self>, w: &mut World, req: Request) {
        let Some(h) = w.ext::<Hub>() else { return };
        let studio = self.clone();
        let serial = self.serial.get();
        self.message(w, "Saving…");
        request(w, self.item, req, move |w, res| {
            if !w.rt.signal_alive(h.changed.id) {
                return;
            }
            match res {
                Ok(value) => {
                    h.accept(w, value);
                    if studio.active(w) && serial == studio.serial.get() {
                        studio.close(w);
                        w.notices.push("Appearance updated".into())
                    }
                }
                Err(err) => {
                    if serial == studio.serial.get() {
                        studio.message(w, err)
                    }
                }
            }
        });
    }
    pub(super) fn save_entry(
        self: &Rc<Self>,
        w: &mut World,
        name: String,
        recipe: Recipe,
        replace: Option<String>,
    ) {
        let Some(h) = w.ext::<Hub>() else { return };
        let mut lib = h.library.borrow().clone();
        let id = replace
            .clone()
            .unwrap_or_else(|| format!("{:016x}", fastrand::u64(..)));
        let e = self.state.borrow();
        let mut placement = e.draft.placement.clone();
        placement.eyes = Placement::default().eyes;
        let entry = Preset {
            id: id.clone(),
            name: name.trim().chars().take(64).collect(),
            recipe,
            placement,
        };
        if entry.name.is_empty() {
            return self.message(w, "Name your preset.");
        }
        if replace.is_some() {
            let Some(old) = lib.entries.iter_mut().find(|p| p.id == id) else {
                return self.message(w, "This preset is no longer available.");
            };
            *old = entry;
        } else {
            lib.entries.insert(0, entry)
        }
        let copy = e.route != Route::Save;
        drop(e);
        let s = self.clone();
        let serial = self.serial.get();
        h.save(w, self.item, lib, move |w, res| {
            if !s.active(w) || serial != s.serial.get() {
                return;
            }
            match res {
                Ok(()) => {
                    if !copy {
                        s.state.borrow_mut().draft.preset = Some(id);
                        s.navigate(w, Route::Edit)
                    }
                    s.message(
                        w,
                        if copy {
                            "Copied to your presets."
                        } else {
                            "Preset saved."
                        },
                    )
                }
                Err(e) => s.message(w, e),
            }
        });
    }
    pub(super) fn library(self: &Rc<Self>, w: &mut World, page: NodeIdx, route: Route) {
        let Some(h) = w.ext::<Hub>() else { return };
        let lib = h.library.borrow().clone();
        let draft = self.state.borrow().draft.clone();
        match route {
            Route::Original => {
                let target = self.state.borrow().actor.clone();
                let mut value = h.current(&target);
                value.portrait = None;
                hint(
                    w,
                    page,
                    &format!(
                        "Restore the previous picture for {}? The current pattern will be removed from the profile.",
                        self.state.borrow().name
                    ),
                );
                let line = look::wrap_row(w, page);
                self.button(w, line, "Cancel", |s, w| s.back(w));
                self.action(w, line, "Restore picture", move |s, w| {
                    s.send(
                        w,
                        Request::Apply {
                            owner: h.owner.borrow().clone(),
                            target: target.clone(),
                            value: value.clone(),
                        },
                    )
                });
            }
            Route::Library => {
                if lib.entries.is_empty() {
                    hint(w, page, "Save a preset or copy a pattern from a profile.")
                }
                for (i, entry) in lib.entries.iter().enumerate() {
                    let line = look::wrap_row(w, page);
                    thumbnail(w, line, &entry.recipe, 74., false);
                    let mut chosen = Draft::new(entry.recipe.clone(), entry.placement.clone());
                    chosen.preset = Some(entry.id.clone());
                    chosen.placement.eyes = draft.placement.eyes;
                    self.button(w, line, &entry.name, move |s, w| {
                        s.change(w, |d| *d = chosen.clone());
                        s.navigate(w, Route::Edit)
                    });
                    hint(
                        w,
                        line,
                        &format!(
                            "{:08X}  ·  {}  ·  {} colors  ·  {} locked",
                            entry.recipe.seed,
                            if entry.recipe.live { "Live" } else { "Static" },
                            entry.recipe.colors.len(),
                            entry.recipe.settings.iter().filter(|p| p.locked).count()
                        ),
                    );
                    self.icon(w, line, Icon::Pencil, "Rename preset", move |s, w| {
                        s.navigate(w, Route::Rename(i))
                    });
                    self.icon(w, line, Icon::Close, "Delete preset", move |s, w| {
                        s.navigate(w, Route::Remove(i))
                    });
                }
            }
            Route::Save => {
                let r = draft.recipe;
                let current = lib
                    .entries
                    .iter()
                    .find(|p| Some(&p.id) == draft.preset.as_ref());
                thumbnail(w, page, &r, 180., false);
                let name = look::field(
                    w,
                    page,
                    "Preset name",
                    &current
                        .map(|p| p.name.clone())
                        .unwrap_or_else(|| format!("Pattern {:08X}", r.seed)),
                    64,
                );
                let row = look::wrap_row(w, page);
                if let Some(entry) = current {
                    let (recipe, id) = (r.clone(), entry.id.clone());
                    self.action(w, row, "Save changes", move |s, w| {
                        s.save_entry(
                            w,
                            look::field_text(w, name),
                            recipe.clone(),
                            Some(id.clone()),
                        )
                    });
                }
                self.button(
                    w,
                    row,
                    if current.is_some() {
                        "Save as new"
                    } else {
                        "Save preset"
                    },
                    move |s, w| s.save_entry(w, look::field_text(w, name), r.clone(), None),
                );
            }
            Route::Remove(i) | Route::Rename(i) => {
                let Some(entry) = lib.entries.get(i) else {
                    return;
                };
                let rename = route == Route::Rename(i);
                let name = if rename {
                    Some(look::field(w, page, "Preset name", &entry.name, 64))
                } else {
                    hint(
                        w,
                        page,
                        &format!(
                            "Remove “{}” from this device? Applied pictures will stay in place.",
                            entry.name
                        ),
                    );
                    None
                };
                let row = look::wrap_row(w, page);
                self.button(w, row, "Cancel", |s, w| s.back(w));
                self.action(
                    w,
                    row,
                    if rename { "Rename" } else { "Delete" },
                    move |s, w| {
                        let mut updated = lib.clone();
                        let id = updated.entries[i].id.clone();
                        if let Some(name) = name {
                            let text = look::field_text(w, name);
                            if text.trim().is_empty() {
                                return s.message(w, "Name your preset.");
                            }
                            updated.entries[i].name = text.trim().to_owned()
                        } else {
                            updated.entries.remove(i);
                        }
                        let editor = s.clone();
                        h.save(w, s.item, updated, move |w, result| match result {
                            Ok(()) => {
                                let mut e = editor.state.borrow_mut();
                                if !rename && e.draft.preset.as_ref() == Some(&id) {
                                    e.draft.preset = None
                                }
                                drop(e);
                                editor.navigate(w, Route::Library)
                            }
                            Err(e) => editor.message(w, e),
                        });
                    },
                );
            }
            _ => {}
        }
    }
}
