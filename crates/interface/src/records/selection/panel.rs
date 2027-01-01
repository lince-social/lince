use super::*;
use lince_boards::assertions::{editor, syntax};
use lince_content::rows::NodeKind;
use lince_content::style::Visual;

pub(super) fn count(n: usize, noun: &str) -> String {
    if n == 1 {
        format!("1 {noun}")
    } else {
        format!("{n} {noun}s")
    }
}

pub(super) fn label(preset: &Preset) -> String {
    syntax::chip_text(
        &preset.concept,
        preset.target.as_deref(),
        preset.address.as_deref(),
        preset.amount.as_deref(),
        preset.unit.as_deref(),
    )
}

pub(super) fn dismiss(w: &mut World, include_dialog: bool) {
    let st = state(w);
    let panel = st
        .panel
        .borrow_mut()
        .take_if(|(_, dialog)| !*dialog || include_dialog);
    if let Some((item, dialog)) = panel {
        if dialog {
            w.modal(item, false);
            let selected = st
                .selected
                .borrow()
                .iter()
                .copied()
                .filter(|id| w.items.contains_key(id))
                .collect();
            w.select(selected);
        }
        w.remove(&[item]);
    }
}

fn show(w: &mut World, title: &str, size: [f32; 2], dialog: bool, build: Builder) {
    dismiss(w, true);
    let item = w
        .alloc_item()
        .unwrap_or_else(lince_workspace::areas::spare_item);
    state(w).panel.replace(Some((item, dialog)));
    w.declare(
        item,
        title,
        build,
        DeclareAt {
            workspace: w.location.workspace,
            pose: Pose::flat(0., 0.),
            size,
            layer: if dialog { layer::MENU } else { layer::TOOLTIP },
        },
    );
    w.pin(
        item,
        Some(ScreenPin {
            anchor: if dialog { [0.5, 0.5] } else { [0.5, 0.] },
            offset: if dialog { [0., 0.] } else { [0., 28.] },
            scale: 1.,
        }),
    );
    w.set_visible(item, Visible::Shown(true));
    if dialog {
        w.modal(item, true);
    }
    w.build_item(item);
}

fn header(w: &mut World, root: NodeIdx, title: &str) -> NodeIdx {
    let frame = kit::frame(w, root);
    let row = kit::row(w, frame, 12.);
    kit::title(w, row, title);
    let cancel = kit::button(w, row, "Cancel", |w| dismiss(w, true));
    look::on_key(w, cancel, |w, _, key, _| {
        if key != keysym::ESCAPE {
            return false;
        }
        dismiss(w, true);
        true
    });
    w.set_focus(Some(cancel));
    frame
}

fn list(w: &mut World, frame: NodeIdx) -> NodeIdx {
    w.node(
        frame,
        NodeKind::Box,
        LayoutStyle::column()
            .w(Sizing::Fill(1.))
            .h(Sizing::Fill(1.))
            .gap(6.)
            .scroll_y(),
        Visual::NONE,
    )
}

pub(super) fn preview(w: &mut World, count: usize, raw: &str) {
    let st = state(w);
    let text = format!("{count} selected    Quantity    {raw}▏");
    let root = w.rt.root();
    let signal = *st
        .amount
        .borrow_mut()
        .get_or_insert_with(|| w.within(root, |w| w.signal(Arc::<str>::from(""))));
    w.set(signal, Arc::<str>::from(text));
    if matches!(*st.panel.borrow(), Some((_, false))) {
        return;
    }
    show(
        w,
        "Set quantity",
        [364., 58.],
        false,
        Rc::new(move |w, _, root| {
            let frame = kit::frame(w, root);
            w.bound_label(
                frame,
                LayoutStyle::default(),
                kit::text(kit::SUBTITLE, kit::INK),
                move |w| w.get(signal),
            );
        }),
    );
}

pub(super) fn amount(w: &mut World, records: Vec<u64>) {
    if records.is_empty() {
        w.notices.push("Select Records first.".into());
        return;
    }
    show(
        w,
        "Set quantity",
        [368., 184.],
        true,
        Rc::new(move |w, _, root| {
            let frame = header(w, root, &format!("{} selected", records.len()));
            let input = kit::input(w, frame, "Quantity", 64);
            w.set_focus(Some(input));
            let records = records.clone();
            let submit = move |w: &mut World| {
                let value = kit::field_text(w, input);
                if nucleus::DecimalValue::parse_inferred(&value).is_err() {
                    w.notices.push("Enter an exact decimal quantity.".into());
                    return;
                }
                dismiss(w, true);
                send(w, Request::Quantity(records.clone(), value), Direction::New);
            };
            kit::on_submit(w, input, submit.clone());
            kit::button(w, frame, "Set quantity", submit);
        }),
    );
}

pub(super) fn presets(w: &mut World, records: Vec<u64>) {
    show(
        w,
        "Assertion stash",
        [460., 514.],
        true,
        Rc::new(move |w, _, root| {
            let frame = header(w, root, "Assertion stash");
            let choices = stash(w);
            let caption = choices.current().map_or_else(
                || "Choose a Concept below".into(),
                |s| format!("Active    {}", label(&s)),
            );
            kit::label(w, frame, kit::BODY, kit::ACCENT, &caption);
            kit::label(
                w,
                frame,
                kit::SMALL,
                kit::MUTED,
                "With the link shortcut held, click to apply or drag to another Record.",
            );
            if !records.is_empty() && choices.current().is_some() {
                let row = kit::row(w, frame, 8.);
                for (action, remove) in [("Apply", false), ("Retract", true)] {
                    let targets = records.clone();
                    kit::button(
                        w,
                        row,
                        &format!("{action} on {}", count(targets.len(), "Record")),
                        move |w| {
                            dismiss(w, true);
                            apply(w, targets.clone(), None, remove);
                        },
                    );
                }
            }
            let col = list(w, frame);
            for (index, preset) in choices.entries.iter().enumerate() {
                let row = kit::row(w, col, 6.);
                let selected = choices.active == index;
                let b = kit::button(w, row, &label(preset), move |w| {
                    let mut stash = stash(w);
                    stash.active = index;
                    if let Some(preset) = stash.current() {
                        w.notices
                            .push(format!("Active assertion  {}", label(&preset)).into());
                    }
                    save_stash(w, stash);
                    dismiss(w, true);
                });
                look::flat_choice(w, b, move |_| selected);
                let records = records.clone();
                kit::named_button(w, row, "×", "Remove assertion from stash", move |w| {
                    let mut stash = stash(w);
                    if index < stash.entries.len() {
                        stash.entries.remove(index);
                        if index < stash.active || stash.active >= stash.entries.len() {
                            stash.active = stash.active.saturating_sub(1);
                        }
                        save_stash(w, stash);
                        presets(w, records.clone());
                    }
                });
            }
            kit::label(
                w,
                col,
                kit::SMALL,
                kit::MUTED,
                "Type # for a Concept or @ for a Record. Tab completes a suggestion.",
            );
            let draft = editor::draft(w, col);
            let targets = records.clone();
            kit::button(w, col, "Save and activate", move |w| {
                let entries = match draft.take(w) {
                    Ok(entries) if !entries.is_empty() => entries,
                    _ => return,
                };
                let mut choices = stash(w);
                for e in entries {
                    let entry = Preset {
                        concept: e.concept,
                        pinned: e.pinned,
                        target: e.target,
                        address: e.address,
                        amount: e.amount,
                        unit: e.unit,
                    };
                    if let Some(index) = choices.entries.iter().position(|item| *item == entry) {
                        choices.active = index;
                    } else if choices.entries.len() < 40 {
                        choices.active = choices.entries.len();
                        choices.entries.push(entry);
                    } else {
                        w.notices
                            .push("The stash holds up to 40 assertions.".into());
                        return;
                    }
                }
                save_stash(w, choices);
                presets(w, targets.clone());
            });
            let hidden = state(w)
                .areas
                .borrow()
                .iter()
                .filter(|(_, ws)| **ws == w.location.workspace)
                .filter_map(|(area, _)| {
                    let set = w.peek(Areas::hidden(w, *area)?)?;
                    (!set.is_empty()).then_some((*area, BTreeSet::new()))
                })
                .collect::<Exclusions>();
            if !hidden.is_empty() {
                kit::button(
                    w,
                    frame,
                    "Show all hidden Records in this workspace",
                    move |w| {
                        dismiss(w, true);
                        visibility(w, w.location.workspace, hidden.clone(), Direction::New);
                    },
                );
            }
        }),
    );
}

fn name(w: &World, uid: &str) -> String {
    if let Some(i) = w.ext::<Installed>()
        && let Some(field) = w.schema.id("head")
    {
        let key = i
            .uids
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .id(uid);
        let head = w.store.peek(key, field).display();
        if !head.is_empty() {
            return head.chars().take(22).collect();
        }
    }
    uid.to_owned()
}

pub(super) fn cut(w: &mut World, links: Vec<Link>) {
    if links.is_empty() {
        w.notices.push("No editable links crossed.".into());
        return;
    }
    show(
        w,
        "Cut relationships",
        [542., 370.],
        true,
        Rc::new(move |w, _, root| {
            let frame = header(
                w,
                root,
                &format!("Cut {}?", count(links.len(), "relationship")),
            );
            kit::label(
                w,
                frame,
                kit::SMALL,
                kit::MUTED,
                "Select a direction below, or cut every listed relationship.",
            );
            let col = list(w, frame);
            let active = stash(w).current();
            let mut matching = Vec::new();
            for link in &links {
                let caption = format!(
                    "{}  →  #{}  →  {}",
                    name(w, &link.from),
                    link.kind,
                    name(w, &link.to)
                );
                let chosen = link.clone();
                kit::button(w, col, &caption, move |w| {
                    dismiss(w, true);
                    send(w, Request::Cut(vec![chosen.clone()]), Direction::New);
                });
                if active.as_ref().is_some_and(|entry| {
                    entry
                        .pinned
                        .as_ref()
                        .map_or(entry.concept == link.kind, |id| *id == link.predicate)
                }) {
                    matching.push(link.clone());
                }
            }
            if !matching.is_empty() && matching.len() < links.len() {
                kit::button(
                    w,
                    frame,
                    &format!("Cut {} matching the active assertion", matching.len()),
                    move |w| {
                        dismiss(w, true);
                        send(w, Request::Cut(matching.clone()), Direction::New);
                    },
                );
            }
            if links.len() > 1 {
                let all = links.clone();
                kit::button(w, frame, "Cut all listed links", move |w| {
                    dismiss(w, true);
                    send(w, Request::Cut(all.clone()), Direction::New);
                });
            }
        }),
    );
}

pub(super) fn delete(w: &mut World, items: Vec<ItemId>, records: Vec<u64>, model: Rc<Model>) {
    show(
        w,
        "Remove selection",
        [448., 290.],
        true,
        Rc::new(move |w, _, root| {
            let frame = header(w, root, &format!("{} selected", count(items.len(), "item")));
            let generated = items
                .iter()
                .filter(|item| {
                    w.items
                        .get(item)
                        .and_then(|i| i.owner)
                        .is_some_and(|o| Areas::hidden(w, o).is_some())
                })
                .copied()
                .collect::<Vec<_>>();
            let placed = items
                .iter()
                .filter(|item| w.items.get(item).is_some_and(|i| i.owner.is_none()))
                .copied()
                .collect::<Vec<_>>();
            kit::label(
                w,
                frame,
                kit::SMALL,
                kit::MUTED,
                "Removing items from this workspace keeps the Records.",
            );
            if !generated.is_empty() {
                kit::button(
                    w,
                    frame,
                    &format!("Remove {} from this view", count(generated.len(), "node")),
                    move |w| {
                        dismiss(w, true);
                        hide(w, &generated);
                    },
                );
            }
            if !placed.is_empty() {
                let model = model.clone();
                kit::button(
                    w,
                    frame,
                    &format!(
                        "Remove {} from workspace",
                        count(placed.len(), "placed item")
                    ),
                    move |w| {
                        dismiss(w, true);
                        model.push(Op::DeleteItems(placed.clone()));
                    },
                );
            }
            let records = records.clone();
            let danger = kit::button(
                w,
                frame,
                &format!("Delete {}…", count(records.len(), "Record")),
                move |w| {
                    confirm_delete(w, records.clone());
                },
            );
            look::tip(w, danger, "Review deletion across all views", false);
        }),
    );
}

fn confirm_delete(w: &mut World, records: Vec<u64>) {
    show(
        w,
        "Confirm Record deletion",
        [440., 284.],
        true,
        Rc::new(move |w, _, root| {
            let frame = header(
                w,
                root,
                &format!("Delete {}?", count(records.len(), "Record")),
            );
            kit::label(
                w,
                frame,
                kit::BODY,
                kit::DANGER,
                "Deletion applies to every view.",
            );
            let col = list(w, frame);
            if let Some(field) = w.schema.id("head") {
                for &record in records.iter().take(50) {
                    let title = w.store.peek(record, field).display();
                    kit::label(w, col, kit::SMALL, kit::INK, &title);
                }
                if records.len() > 50 {
                    kit::label(
                        w,
                        col,
                        kit::SMALL,
                        kit::MUTED,
                        &format!("… and {} more", records.len() - 50),
                    );
                }
            }
            let records = records.clone();
            kit::button(w, frame, "Delete Records everywhere", move |w| {
                dismiss(w, true);
                send(w, Request::Delete(records.clone()), Direction::New);
            });
        }),
    );
}
