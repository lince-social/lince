use super::*;
use lince_content::drag::DRAG_TRAVEL;
use lince_content::held::{Held, HeldFn};
use lince_content::vocab::CursorShape;
use std::collections::BTreeMap;

type Preview = Option<(u32, u32)>;

pub(super) fn build(
    w: &mut World,
    page: NodeIdx,
    m: &Rc<Model>,
    removing: Signal<Option<u32>>,
    workspace: u8,
) {
    let list = look::column(w, page, 4.0);
    w.semantics(
        list,
        Semantics {
            role: Role::List,
            name: Some(look::tr(look::Tr::Workspaces).into()),
            ..Default::default()
        },
    );
    let editing = w.signal(None);
    let preview = w.signal(Preview::None);
    let spaces = m.workspaces;
    let numbers = w.signal(BTreeMap::<u32, u32>::new());
    let m = m.clone();
    look::keyed(
        w,
        list,
        move |w| {
            let mut rows = w.get(spaces);
            if let Some((id, target)) = w.get(preview)
                && let Some(from) = rows.iter().position(|r| r.id == id)
                && let Some(to) = rows.iter().position(|r| r.id == target)
            {
                let moved = rows.remove(from);
                rows.insert(to, moved);
                for (i, r) in rows.iter_mut().enumerate() {
                    if r.number.is_some() {
                        r.number = Some(i as u32 + 1);
                    }
                }
            }
            w.set(
                numbers,
                rows.iter()
                    .filter_map(|r| Some((r.id, r.number?)))
                    .collect(),
            );
            let edit = w.get(editing);
            let many = rows.len() > 1;
            rows.iter()
                .map(|r| {
                    (
                        r.id,
                        r.name.clone(),
                        r.current(workspace),
                        many,
                        edit == Some(r.id),
                    )
                })
                .collect()
        },
        move |w, list, &(id, ref name, active, many, renaming)| {
            let row = w.owner_node(
                list,
                NodeKind::Box,
                LayoutStyle::row()
                    .w(Sizing::Fill(1.0))
                    .gap(8.0)
                    .align(Align::Start, Align::Centre),
                Visual::NONE,
            );
            w.semantics(
                row,
                Semantics {
                    role: Role::ListItem,
                    name: Some(name.clone()),
                    selected: Some(active),
                    ..Default::default()
                },
            );
            w.effect(move |w| {
                let moving = w.get(preview).is_some_and(|p| p.0 == id);
                if moving {
                    w.reveal_after_layout(row);
                }
                w.set_visual(
                    row,
                    Visual {
                        fill: look::choice_fill(active, moving),
                        border: 2.0,
                        border_colour: if moving { ACCENT } else { 0 },
                        ..Visual::NONE
                    },
                );
            });
            w.bound_label(
                row,
                LayoutStyle::default().w(Sizing::Fixed(24.0)),
                look::text(BODY, MUTED),
                move |w| {
                    w.with(numbers, |map| map.get(&id).copied())
                        .map_or(Arc::from("·"), |n| n.to_string().into())
                },
            );
            let mut handles = vec![row];
            let layout = LayoutStyle::default().w(Sizing::Fill(1.0)).pad(4.0);
            let field = if renaming {
                Some(look::input(
                    w,
                    row,
                    layout,
                    "Workspace name",
                    name,
                    MAX_NAME,
                ))
            } else {
                let label = w.label(
                    row,
                    layout,
                    look::text(BODY, if active { INK } else { ACCENT }),
                    name,
                );
                if active {
                    w.semantics(
                        label,
                        Semantics {
                            role: Role::Label,
                            ..Default::default()
                        },
                    );
                } else {
                    let m = m.clone();
                    look::make_button(w, label, None, move |w| {
                        m.push_on(Op::SwitchWorkspace(id), w.location);
                    });
                    handles.push(label);
                }
                None
            };
            let buttons = w.node(row, NodeKind::Box, LayoutStyle::row(), Visual::NONE);
            let pencil = if let Some(field) = field {
                editor(w, buttons, field, editing, id, name.clone(), m.clone())
            } else {
                let rename = look::tr(look::Tr::Rename);
                icon::icon_button(
                    w,
                    buttons,
                    Icon::Pencil,
                    &format!("{rename} {name}"),
                    move |w| {
                        w.set(removing, None);
                        w.set(editing, Some(id));
                    },
                )
            };
            if many {
                let remove = look::tr(look::Tr::Remove);
                let close = icon::icon_button(
                    w,
                    buttons,
                    Icon::Close,
                    &format!("{remove} {name}"),
                    move |w| {
                        w.set(editing, None);
                        w.set(removing, Some(id));
                    },
                );
                for &node in &handles {
                    w.rows.handlers.entry(node).or_default().cursor = CursorShape::Grab;
                }
                let drag = drag_handler(list, id, preview, m.clone());
                for node in handles.into_iter().chain([pencil, close]) {
                    w.on_held(node, drag.clone());
                }
                w.on_cleanup(move |w| {
                    if w.peek(preview).flatten().is_some_and(|p| p.0 == id) {
                        w.set(preview, None);
                    }
                });
            }
            row
        },
    );
}

fn editor(
    w: &mut World,
    buttons: NodeIdx,
    field: NodeIdx,
    editing: Signal<Option<u32>>,
    id: u32,
    original: Arc<str>,
    m: Rc<Model>,
) -> NodeIdx {
    let save = look::tr(look::Tr::Save);
    let label = format!("{save} {original}");
    let commit = move |w: &mut World| {
        let Some(fs) = w.fields.get(&field) else {
            return;
        };
        if fs.field.is_composing() {
            return;
        }
        let name = fs.field.text().trim();
        if !name.is_empty() && name != original.as_ref() {
            m.push(Op::RenameWorkspace {
                id,
                name: name.into(),
            });
        }
        w.set(editing, None);
    };
    look::on_submit(w, field, commit.clone());
    look::on_key(w, field, move |w, _, key, _| {
        if key != keysym::ESCAPE {
            return false;
        }
        w.set(editing, None);
        true
    });
    let check = icon::icon_button(w, buttons, Icon::Check, &label, commit);
    w.focus_field(field);
    if let Some(fs) = w.fields.get_mut(&field) {
        fs.field.area_mut().select_all();
        w.field_changed(field);
    }
    check
}

fn drag_handler(list: NodeIdx, id: u32, preview: Signal<Preview>, m: Rc<Model>) -> HeldFn {
    let start = Cell::new(0.0);
    let slots = RefCell::new(Vec::new());
    Rc::new(move |w, node, held| match held {
        Held::Begin { point } => {
            let Some((bounds, _)) = w.layout_bounds(node) else {
                return;
            };
            start.set(bounds[1] + point[1]);
            let rows = w.peek(m.workspaces).unwrap_or_default();
            let half_gap = w.layout_of(list).gap[1] * 0.5;
            *slots.borrow_mut() = w
                .rows
                .children(list)
                .zip(rows)
                .map(|(child, r)| {
                    let b = w.rows.lbox[child as usize];
                    (r.id, b.y + b.h + half_gap)
                })
                .collect();
        }
        Held::Move { travel } => {
            if w.peek(preview).flatten().is_none() {
                if travel[0].hypot(travel[1]) < DRAG_TRAVEL {
                    return;
                }
                w.cancel_press();
            }
            let Some((bounds, _)) = w.layout_bounds(list) else {
                return;
            };
            let y = start.get() + travel[1] - bounds[1];
            let slots = slots.borrow();
            if let Some(&(target, _)) = slots
                .iter()
                .find(|(_, end)| y < *end)
                .or_else(|| slots.last())
            {
                w.set(preview, Some((id, target)));
            }
        }
        Held::End { released } => {
            slots.borrow_mut().clear();
            if let Some((source, target)) = w.peek(preview).flatten()
                && source == id
            {
                w.set(preview, None);
                if released && id != target {
                    m.push(Op::MoveWorkspace { id, target });
                }
            }
        }
    })
}
