use crate::model::{Model, Op, Setting};
use lince_content::reactive::RtExt;
use lince_content::rows::{NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{Align, LayoutStyle, Overflow, Sizing, Visual};
pub use lince_content::vocab::ZOOM_STEP;
use lince_content::vocab::{CameraOp, ItemId};
use lince_content::world::{BodyHit, Builder, Stroke, World};
use lince_controls::icon::Icon;
use lince_controls::look::toolbar::{BUTTON, SCALE, SIDE, icon_button};
use lince_controls::look::{self, INK};
use std::rc::Rc;
use std::sync::Arc;

pub const CONTROL_H: f32 = SIDE;
pub const EDIT_W: f32 = SIDE;
pub const ROW_H: f32 = 48.0;
pub const PAD: f32 = (ROW_H - CONTROL_H) * 0.5;
pub const CORNER: f32 = look::MIN_TARGET;
pub const REVEAL_MS: u32 = 200;
pub const SIZE: [f32; 2] = [strip_width(), ROW_H];
pub type Bell = Rc<dyn Fn(&mut World, NodeIdx) -> NodeIdx>;

pub struct VoiceIndicator(pub Rc<dyn Fn(&mut World, NodeIdx)>);

pub const EDIT_OFF: &str = "Edit mode";
pub const EDIT_ON: &str = "Done editing";

pub fn zoom_text(zoom: f64) -> String {
    let p = zoom * 100.0;
    if p < 1.0 {
        format!("{p:.2}%")
    } else if p < 10.0 {
        format!("{p:.1}%")
    } else {
        format!("{}%", p.round())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Control {
    Focus,
    Tiling,
    View,
    Floor,
    Recenter,
    BringHere,
    ZoomOut,
    Percent,
    ZoomIn,
    Shortcuts,
    Notifications,
}

pub const CONTROLS: [(Control, f32); 10] = [
    (Control::Focus, 80.0 * SCALE),
    (Control::Tiling, 80.0 * SCALE),
    (Control::View, 60.0 * SCALE),
    (Control::Floor, SIDE),
    (Control::Recenter, SIDE),
    (Control::BringHere, SIDE),
    (Control::ZoomOut, SIDE),
    (Control::Percent, 64.0 * SCALE),
    (Control::ZoomIn, SIDE),
    (Control::Shortcuts, SIDE),
];
pub const GAP: f32 = 6.0;
pub const CAPTION: f32 = look::BODY * SCALE;
pub const VIEW_CAPTION: f32 = look::SMALL * SCALE;
pub const WHEEL_STEP: f32 = 24.0;

const fn strip_width() -> f32 {
    let mut width = PAD * 2.0 + EDIT_W + GAP + CONTROL_H;
    let mut i = 0;
    while i < CONTROLS.len() {
        width += GAP + CONTROLS[i].1;
        i += 1;
    }
    width
}

fn control(w: &mut World, parent: NodeIdx, width: f32) -> NodeIdx {
    w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::row()
            .fixed(width, CONTROL_H)
            .align(Align::Centre, Align::Centre),
        BUTTON,
    )
}

fn rename(w: &mut World, n: NodeIdx, name: Arc<str>) {
    w.rows.handlers.entry(n).or_default().tooltip = Some(name.clone());
    if let Some(sem) = w.rows.semantics.get_mut(&n)
        && sem.name.as_ref() != Some(&name)
    {
        sem.name = Some(name);
        w.sem_dirty.insert(n);
    }
}

fn strip_group(item: ItemId) -> u64 {
    0x5442_0000_0000_0000 | u64::from(item)
}

pub fn toolbar(model: Rc<Model>, workspace: u8, bell: Option<Bell>) -> Builder {
    Rc::new(move |w: &mut World, item: ItemId, root: NodeIdx| {
        let edit = w.edit_signal(workspace);
        if let Some(it) = w.items.get_mut(&item) {
            it.body = BodyHit::None;
        }
        w.set_layout(
            root,
            LayoutStyle::column()
                .w(Sizing::Fill(1.0))
                .h(Sizing::Fill(1.0))
                .align(Align::Start, Align::End),
        );
        look::edit_body(w, root);
        let row = w.node(
            root,
            NodeKind::Box,
            LayoutStyle {
                padding: [PAD; 4],
                max: [f32::INFINITY, ROW_H],
                ..LayoutStyle::row()
                    .w(Sizing::Fill(1.0))
                    .gap(GAP)
                    .align(Align::Start, Align::Centre)
            },
            Visual::NONE,
        );
        w.semantics(
            row,
            Semantics {
                role: Role::Group,
                name: Some("Workspace controls".into()),
                ..Default::default()
            },
        );
        let toggle = icon_button(
            w,
            row,
            Icon::Paintbrush,
            look::tr(look::Tr::EditMode),
            move |w| {
                let on = w.peek(edit).unwrap_or(false);
                w.set_workspace_edit_mode(workspace, !on);
            },
        );
        look::tip(w, toggle, look::tr(look::Tr::EditMode), true);
        w.effect(move |w| {
            let name: Arc<str> = Arc::from(if w.get(edit) {
                look::tr(look::Tr::DoneEditing)
            } else {
                look::tr(look::Tr::EditMode)
            });
            w.untrack(|w| rename(w, toggle, name));
        });
        w.set_navigates(toggle, true);
        let mut was = w.untrack(|w| w.get(edit));
        w.effect(move |w| {
            let on = w.get(edit);
            if was && !on && w.location.workspace == workspace {
                w.untrack(|w| w.set_focus(Some(toggle)));
            }
            was = on;
        });
        if let Some(indicator) = w.ext::<VoiceIndicator>() {
            (indicator.0)(w, row);
        }
        let watched = model.clone();
        let grouped = w.memo(move |w| !watched.toolbar_split(w, workspace));
        let (model, bell) = (model.clone(), bell.clone());
        w.effect(move |w| {
            let grouped = w.read(grouped);
            let (buttons, base) = w.untrack(|w| {
                if grouped {
                    strip(w, row, item, &model, workspace, bell.as_ref())
                } else {
                    (row, EDIT_W + 2. * PAD + voice_width(w))
                }
            });
            let layout = model.clone();
            let arrangement = w.memo(move |w| {
                let spatial = layout.is_spatial(w, workspace);
                let width = w.item_size(item)[0];
                (
                    spatial,
                    spatial && width > 0. && width < base + COMPACT_TRAVEL,
                )
            });
            let layout = model.clone();
            w.effect(move |w| {
                let (spatial, stacked) = w.read(arrangement);
                w.untrack(|w| {
                    let width = base + if spatial { TRAVEL_WIDTH } else { 0. };
                    w.control_size(item, [width, if stacked { 2. * ROW_H } else { ROW_H }]);
                    if spatial {
                        let (target, before) = if stacked {
                            let target = w.node(
                                root,
                                NodeKind::Box,
                                LayoutStyle::row()
                                    .w(Sizing::Fill(1.0))
                                    .h(Sizing::Fixed(ROW_H))
                                    .pad(PAD)
                                    .gap(GAP)
                                    .align(Align::End, Align::Centre),
                                Visual::NONE,
                            );
                            (target, PAD * 2.)
                        } else {
                            (buttons, base)
                        };
                        spatial_controls(w, target, item, workspace, &layout, before);
                    }
                });
            });
        });
    })
}

const TRAVEL_WIDTH: f32 = 396.;
const COMPACT_TRAVEL: f32 = 264.;

fn voice_width(w: &World) -> f32 {
    if w.ext::<VoiceIndicator>().is_some() {
        CONTROL_H + GAP
    } else {
        0.
    }
}

fn spatial_controls(
    w: &mut World,
    row: NodeIdx,
    item: ItemId,
    workspace: u8,
    model: &Model,
    base: f32,
) {
    use lince_content::vocab::SpatialTravel::{Fly, Orbit, Walk};
    let travel = model.travel;
    let state = w.signal(
        w.peek(travel)
            .and_then(|m| m.get(&workspace).copied())
            .unwrap_or((Fly, 1.)),
    );
    w.effect(move |w| {
        if let Some(value) = w.with(travel, |m| m.get(&workspace).copied()) {
            w.set(state, value);
        }
    });
    for mode in [Walk, Fly, Orbit] {
        let n = look::button(w, row, mode.name(), move |w| {
            let Some((_, speed)) = w.peek(state) else {
                return;
            };
            w.camera(item, CameraOp::Travel { mode, speed });
            w.set(state, (mode, speed));
        });
        w.effect(move |w| {
            let active = w.get(state).0 == mode;
            w.set_visual(
                n,
                Visual {
                    fill: if active {
                        lince_content::theme::colour(lince_content::theme::slot::ACCENT)
                    } else {
                        BUTTON.fill
                    },
                    ..BUTTON
                },
            );
        });
    }
    let roomy = w.memo(move |w| w.item_size(item)[0] >= base + TRAVEL_WIDTH - 4.);
    w.effect(move |w| {
        if w.read(roomy) {
            for (label, multiplier) in [("Slower", 0.5), ("Faster", 2.)] {
                look::button(w, row, label, move |w| {
                    let Some((mode, speed)) = w.peek(state) else {
                        return;
                    };
                    let speed = (speed * multiplier).clamp(0.25, 4.);
                    w.camera(item, CameraOp::Travel { mode, speed });
                    w.set(state, (mode, speed));
                });
            }
            look::value_label(
                w,
                row,
                LayoutStyle::default(),
                13.,
                INK,
                "Movement speed",
                move |w| Arc::from(format!("{}×", w.get(state).1)),
            );
        } else {
            let n = look::button(w, row, "Speed", move |w| {
                let Some((mode, speed)) = w.peek(state) else {
                    return;
                };
                let speed = if speed >= 4. {
                    0.25
                } else {
                    (speed * 2.).min(4.)
                };
                w.camera(item, CameraOp::Travel { mode, speed });
                w.set(state, (mode, speed));
            });
            w.effect(move |w| {
                let v = w.get(state).1;
                w.untrack(|w| rename(w, n, format!("{}×", v).into()));
            });
        }
    });
}

fn strip(
    w: &mut World,
    row: NodeIdx,
    item: ItemId,
    model: &Rc<Model>,
    workspace: u8,
    bell: Option<&Bell>,
) -> (NodeIdx, f32) {
    let strip = w.node(
        row,
        NodeKind::Scroll,
        LayoutStyle {
            overflow: [Overflow::Scroll, Overflow::Clip],
            ..LayoutStyle::row()
                .w(Sizing::Fill(1.0))
                .h(Sizing::Fixed(CONTROL_H))
                .gap(GAP)
                .align(Align::Start, Align::Centre)
        },
        Visual::NONE,
    );
    let group = strip_group(item);
    w.follow_scroll(group, strip);
    let wheel: lince_content::rows::WheelHandler =
        Rc::new(move |w: &mut World, _n, steps: [f32; 2]| {
            let x = w.scroll_group_offset(group).map_or(0.0, |o| o[0]);
            w.scroll_group_to(group, [x + (steps[0] + steps[1]) * WHEEL_STEP, 0.0]);
        });
    for &(c, width) in &CONTROLS {
        let n = make_control(w, strip, c, width, model, item, workspace);
        w.rows.handlers.entry(n).or_default().wheel = Some(wheel.clone());
    }
    if let Some(bell) = bell {
        let button = bell(w, strip);
        w.rows.handlers.entry(button).or_default().wheel = Some(wheel);
    }
    let base = SIZE[0] + voice_width(w) - if bell.is_some() { 0. } else { CONTROL_H + GAP };
    (strip, base)
}

pub fn standalone(
    model: Rc<Model>,
    workspace: u8,
    control: Control,
    bell: Option<Bell>,
) -> Builder {
    Rc::new(move |w, item, root| {
        if let Some(it) = w.items.get_mut(&item) {
            it.body = BodyHit::None;
        }
        w.set_layout(
            root,
            LayoutStyle::row()
                .w(Sizing::Fill(1.0))
                .h(Sizing::Fill(1.0))
                .pad(PAD)
                .align(Align::Centre, Align::Centre),
        );
        look::edit_body(w, root);
        if control == Control::Notifications
            && let Some(bell) = &bell
        {
            bell(w, root);
        } else {
            let button = make_control(w, root, control, CONTROL_H, &model, item, workspace);
            w.set_layout(
                button,
                LayoutStyle::row()
                    .w(Sizing::Fill(1.0))
                    .h(Sizing::Fill(1.0))
                    .align(Align::Centre, Align::Centre),
            );
        }
    })
}

fn make_control(
    w: &mut World,
    parent: NodeIdx,
    c: Control,
    width: f32,
    m: &Rc<Model>,
    item: ItemId,
    workspace: u8,
) -> NodeIdx {
    match c {
        Control::Shortcuts => crate::shortcuts::quick::button(w, parent, m, workspace),
        Control::Notifications => control(w, parent, width),
        Control::Tiling => {
            let tiling = w.node(
                parent,
                NodeKind::Box,
                LayoutStyle::row()
                    .h(Sizing::Fixed(CONTROL_H))
                    .min_w(CONTROL_H)
                    .pad_xy(10.0 * SCALE, 0.0)
                    .align(Align::Centre, Align::Centre),
                BUTTON,
            );
            let m1 = m.clone();
            look::tip_label(
                w,
                tiling,
                LayoutStyle::default(),
                look::text(CAPTION, INK),
                true,
                move |w| {
                    Arc::from(if m1.is_tiled(w, workspace) {
                        look::tr(look::Tr::TilingOn)
                    } else {
                        look::tr(look::Tr::TilingOff)
                    })
                },
            );
            let m2 = m.clone();
            look::make_button(w, tiling, None, move |w| {
                let on = m2.is_tiled(w, workspace);
                m2.push(Op::Set(Setting::Tiling(!on)));
            });
            tiling
        }
        Control::View => {
            let view = control(w, parent, width);
            let m1 = m.clone();
            look::make_button(w, view, Some(VIEW.into()), move |w| {
                let spatial = w.untrack(|w| m1.is_spatial(w, workspace));
                m1.push(Op::SetSpatial {
                    workspace,
                    spatial: !spatial,
                });
            });
            look::tip(w, view, VIEW_TIP, true);
            w.label(
                view,
                LayoutStyle::default(),
                look::text(VIEW_CAPTION, INK),
                VIEW,
            );
            w.set_navigates(view, true);
            view
        }
        Control::Percent => {
            let m1 = m.clone();
            let pct = control(w, parent, width);
            w.bound_label(
                pct,
                LayoutStyle::default(),
                look::text(CAPTION, INK),
                move |w| {
                    zoom_text(w.with(m1.views, |v| v.get(&workspace).map_or(1.0, |v| v.0))).into()
                },
            );
            look::make_button(
                w,
                pct,
                Some(look::tr(look::Tr::ResetZoom).into()),
                move |w| w.camera(item, CameraOp::ResetZoom),
            );
            w.set_navigates(pct, true);
            look::tip(w, pct, look::tr(look::Tr::ResetZoom), true);
            pct
        }
        Control::Focus => {
            let b = control(w, parent, width);
            w.bound_label(b, LayoutStyle::default(), look::text(CAPTION, INK), |w| {
                Arc::from(look::tr(if w.keyboard_held() {
                    look::Tr::UnfocusTarget
                } else {
                    look::Tr::FocusTarget
                }))
            });
            look::make_button(
                w,
                b,
                Some(look::tr(look::Tr::ShortcutUnfocus).into()),
                |w| w.stage_command(lince_content::vocab::command::FOCUS_TOGGLE),
            );
            w.rows.handlers.entry(b).or_default().keep_focus = true;
            w.set_navigates(b, true);
            look::tip(w, b, look::tr(look::Tr::ShortcutUnfocus), true);
            b
        }
        Control::Floor => {
            let b = icon_button(w, parent, Icon::Floor, FLOOR, move |w| {
                if let Some(open) = w.ext::<lince_component_hosts::FloorEditor>() {
                    (open.0)(w, workspace);
                }
            });
            look::tip(w, b, FLOOR, true);
            b
        }
        Control::Recenter | Control::BringHere | Control::ZoomOut | Control::ZoomIn => {
            let (glyph, name, op) = match c {
                Control::Recenter => (
                    Icon::Recenter,
                    look::tr(look::Tr::Recenter),
                    CameraOp::Recenter,
                ),
                Control::BringHere => (
                    Icon::BringHere,
                    look::tr(look::Tr::BringHere),
                    CameraOp::BringHere,
                ),
                Control::ZoomOut => (
                    Icon::Minus,
                    look::tr(look::Tr::ZoomOut),
                    CameraOp::Zoom(1.0 / ZOOM_STEP),
                ),
                _ => (
                    Icon::Plus,
                    look::tr(look::Tr::ZoomIn),
                    CameraOp::Zoom(ZOOM_STEP),
                ),
            };
            let b = icon_button(w, parent, glyph, name, move |w| {
                w.camera(item, op);
                match c {
                    Control::Recenter => w.report_operation(item, "frame the canvas"),
                    Control::BringHere => w.report_operation(item, "move a Sand"),
                    _ => {}
                }
            });
            w.set_navigates(b, c != Control::BringHere);
            look::tip(w, b, name, true);
            b
        }
    }
}

pub const FOCUS: &str = "Focus / Unfocus";

pub const RESET_ZOOM: &str = "Reset zoom to 100%";

pub const VIEW: &str = "2D / 3D";
pub const VIEW_TIP: &str = "Switch between the flat canvas and the 3D view.";
pub const FLOOR: &str =
    "Edit floor topology: hills, valleys, slopes and other ground-height effects.";

pub fn corner(colour: u32, workspace: u8) -> Builder {
    corner_button(Align::Start, colour, "Show controls", move |w| {
        w.set_workspace_edit_mode(workspace, true)
    })
}

pub fn corner_button(
    side: Align,
    colour: u32,
    name: &'static str,
    click: impl Fn(&mut World) + Copy + 'static,
) -> Builder {
    Rc::new(move |w: &mut World, item: ItemId, root: NodeIdx| {
        if let Some(it) = w.items.get_mut(&item) {
            it.body = BodyHit::None;
        }
        w.set_layout(
            root,
            LayoutStyle::column()
                .w(Sizing::Fill(1.0))
                .h(Sizing::Fill(1.0))
                .align(side, Align::End),
        );
        let glyph = w.node(
            root,
            NodeKind::Box,
            LayoutStyle::default().fixed(GLYPH, GLYPH),
            Visual::NONE,
        );
        w.set_strokes(glyph, triangle(colour, side));
        if lince_content::theme::is_reference(colour) {
            w.effect(move |w| {
                let transparency = lince_controls::theme::number(
                    w,
                    lince_controls::theme::Token::ControlsCornerTransparency,
                )
                .clamp(0.0, 100.0);
                let alpha = (255.0 * (1.0 - transparency / 100.0)).round() as u8;
                w.untrack(|w| w.set_strokes(glyph, triangle(look::faded(colour, alpha), side)));
            });
        }
        look::make_button(w, root, Some(name.into()), click);
    })
}

pub const GLYPH: f32 = 18.0;

fn triangle(colour: u32, side: Align) -> Rc<[Stroke]> {
    let x = |distance| match side {
        Align::End => GLYPH - distance,
        _ => distance,
    };
    (0..GLYPH as u32)
        .map(|y| Stroke {
            a: [x(0.0), y as f32 + 0.5],
            b: [x(y as f32 + 1.0), y as f32 + 0.5],
            width: 1.0,
            colour,
        })
        .collect()
}

pub const CORNER_COLOUR: u32 = look::token(lince_controls::theme::Token::ControlsCornerColor);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_box_holds_the_edit_toggle_and_every_control() {
        let row: f32 = CONTROLS.iter().map(|(_, w)| GAP + w).sum();
        assert_eq!(SIZE[0], 2.0 * PAD + EDIT_W + row + GAP + CONTROL_H);
    }

    #[test]
    fn the_zoom_percentage_has_two_one_or_no_decimals() {
        assert_eq!(zoom_text(0.0001), "0.01%");
        assert_eq!(zoom_text(0.05), "5.0%");
        assert_eq!(zoom_text(1.2), "120%");
        assert_eq!(zoom_text(3.0), "300%");
    }
}
