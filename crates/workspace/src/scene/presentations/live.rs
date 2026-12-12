//! The board's own Content scopes. They outlive an inspector rebuild and each
//! other. Changing the input owner never puts a second edit in the document.

use super::{Action, Presented, Target, Which};
use crate::model::Model;
use crate::scene::{Command, Host, MAX_FIELD};
use lince_content::media::ScaleView;
use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::{NodeIdx, NodeKind};
use lince_content::style::{LayoutStyle, Sizing};
use lince_content::vocab::{ItemId, Pose, ScreenPin, Visible, layer};
use lince_content::world::{Builder, DeclareAt, World};
use lince_controls::look::{self, INK, SMALL};
use std::rc::Rc;
use std::sync::Arc;

struct Installed;

#[derive(Clone, PartialEq)]
struct Data {
    panel: Presented,
    target: Option<Target>,
    parts: Vec<super::Occurrence>,
    paired: bool,
}

struct Panel {
    item: ItemId,
    data: Signal<Option<Data>>,
    at: Option<(u8, Pose)>,
}

fn allocate(w: &mut World) -> ItemId {
    w.alloc_item()
        .unwrap_or_else(lince_controls::screen::next_item)
}

fn card(host: Rc<Host>, data: Signal<Option<Data>>, which: Which) -> Builder {
    Rc::new(move |w: &mut World, item, root| {
        let fill = Sizing::Fill(1.);
        let layout = LayoutStyle::column().w(fill).h(fill);
        w.set_layout(root, layout);
        let card = w.node(
            root,
            NodeKind::Box,
            layout.pad(6.).gap(2.),
            look::floating_visual(),
        );
        look::block_input(w, card);
        let lines = look::column(w, card, 0.);
        let reader = host.clone();
        w.effect(move |w| {
            let Some(data) = w.get(data) else {
                return;
            };
            for line in &data.panel.readout {
                let node = look::label(w, lines, SMALL, INK, line);
                if let Some(part) = data.parts.iter().find(|p| line.starts_with(&*p.name)) {
                    let key = part.key.clone();
                    let reader = reader.clone();
                    look::make_button(w, node, Some(line.clone()), move |w| {
                        (reader.run)(
                            w,
                            item,
                            Command::Presentations(Action::Select {
                                which,
                                key: key.clone(),
                            }),
                        );
                    });
                }
            }
        });
        // Keyed by the owner and selected coordinate. Opening a second view
        // leaves this field, its draft, caret and selection alive.
        let target = w.memo(move |w| w.get(data).and_then(|d| d.target));
        let row = look::row(w, card, 4.);
        let host = host.clone();
        w.effect(move |w| {
            let Some(target) = w.read(target) else {
                let h = host.clone();
                look::button(w, row, "Take input", move |w| {
                    (h.run)(w, item, Command::Presentations(Action::Input { which }));
                });
                return;
            };
            let field = look::input(
                w,
                row,
                LayoutStyle::default().w(fill),
                &format!("{} · x of {} (m)", which.name(), target.name),
                &target.x,
                MAX_FIELD,
            );
            let h = host.clone();
            look::on_submit(w, field, move |w| {
                if w.peek(data).flatten().is_some_and(|d| d.panel.has_input) {
                    let x = look::field_text(w, field);
                    (h.run)(w, item, Command::Presentations(Action::Type { x }));
                }
            });
            let paired = w.memo(move |w| w.get(data).is_some_and(|d| d.paired));
            w.effect(move |w| {
                w.read(paired);
                w.set_focus(Some(field));
            });
        });
    })
}

fn grid(pictures: Signal<Vec<Arc<ScaleView>>>) -> Builder {
    Rc::new(move |w: &mut World, _, root: NodeIdx| {
        w.set_layout(
            root,
            LayoutStyle::column()
                .w(Sizing::Fill(1.))
                .h(Sizing::Fill(1.))
                .gap(2.),
        );
        for y in 0..2 {
            let row = look::row(w, root, 2.);
            w.set_layout(
                row,
                LayoutStyle::row()
                    .w(Sizing::Fill(1.))
                    .h(Sizing::Fill(1.))
                    .gap(2.),
            );
            for x in 0..4 {
                let i = y * 4 + x;
                // Reserve four equal columns even with only one or two cameras.
                // A lone 16:9 picture at full row width would cover both rows.
                let cell = look::column(w, row, 0.);
                let pic = w.memo(move |w| w.with(pictures, |p| p.get(i).cloned()));
                w.effect(move |w| {
                    if let Some(view) = w.read(pic) {
                        let n = w.scale_layer(cell, view.size);
                        w.update_scale_view(n, view);
                    }
                });
            }
        }
    })
}

pub(crate) fn install(w: &mut World, host: &Rc<Host>, model: &Rc<Model>) {
    if w.ext::<Installed>().is_some() {
        return;
    }
    w.set_ext(Rc::new(Installed));
    let root = w.rt.root();
    let host = host.clone();
    let model = model.clone();
    w.within(root, |w| {
        let mut panels = Which::ALL.map(|_| Panel {
            item: allocate(w),
            data: w.signal(None),
            at: None,
        });
        let grid_item = allocate(w);
        let pictures = w.signal(Vec::new());
        let mut grid_workspace = None;
        w.effect(move |w| {
            w.with(model.workspaces, |_| ());
            w.with(model.shown, |_| ());
            let ws = model.notice_workspace(w);
            let view = (host.view)(w);
            let v = &view.presentations;
            w.untrack(|w| {
                for (panel, which) in panels.iter_mut().zip(Which::ALL) {
                    let Some(p) = v.presentations.iter().find(|p| p.open && p.which == which)
                    else {
                        if panel.at.take().is_some() {
                            w.dismiss(panel.item);
                            w.remove_item(panel.item);
                            w.set(panel.data, None);
                        }
                        continue;
                    };
                    let target = v.target.clone().filter(|t| t.which == which && p.has_input);
                    w.set(
                        panel.data,
                        Some(Data {
                            panel: p.clone(),
                            target,
                            parts: v.occurrences.clone(),
                            paired: v.presentations.iter().all(|q| q.open),
                        }),
                    );
                    // 480 × 320 logical px on 75 × 50 World units at Part 1's
                    // authored face. Its model offset is independent of HUD zoom.
                    let mut pose = Pose::flat(0., 0.);
                    let (size, layer) = if let Some(pos) = p.anchor {
                        pose.pos = pos;
                        pose.scale = 75. / 480.;
                        ([480., 320.], 0)
                    } else {
                        ([320., 160.], layer::PANEL)
                    };
                    if panel.at != Some((ws, pose)) {
                        w.declare(
                            panel.item,
                            which.name(),
                            card(host.clone(), panel.data, which),
                            DeclareAt {
                                workspace: ws,
                                pose,
                                size,
                                layer,
                            },
                        );
                        w.set_visible(panel.item, Visible::Shown(true));
                        if which == Which::Hud {
                            w.pin(
                                panel.item,
                                Some(ScreenPin {
                                    anchor: [1., 0.],
                                    offset: [-24., 24.],
                                    scale: 1.,
                                }),
                            );
                        }
                        w.build_item(panel.item);
                        panel.at = Some((ws, pose));
                    }
                }
                w.set(pictures, v.pictures.clone());
                if v.pictures.is_empty() {
                    if grid_workspace.take().is_some() {
                        w.dismiss(grid_item);
                        w.remove_item(grid_item);
                    }
                } else if grid_workspace != Some(ws) {
                    w.declare(
                        grid_item,
                        "Parts grid",
                        grid(pictures),
                        DeclareAt {
                            workspace: ws,
                            pose: Pose::flat(0., 0.),
                            size: [640., 182.],
                            layer: layer::PANEL,
                        },
                    );
                    w.pin(
                        grid_item,
                        Some(ScreenPin {
                            anchor: [1., 1.],
                            offset: [-24., -24.],
                            scale: 1.,
                        }),
                    );
                    w.set_visible(grid_item, Visible::Shown(true));
                    w.build_item(grid_item);
                    grid_workspace = Some(ws);
                }
            });
        });
    });
}
