//! Item controls' 3D and placement rows, as the old Item controls showed them at the top of the
//! panel (`topology/ui.rs`, `terrain/editor.rs`'s `item_controls`, `appearance/ui.rs`):
//!
//! - **"Follow slope: on / off"** (not for an Area): the Stage's `FOLLOW_SLOPE_TOGGLE`. For a
//!   drawn Area, the old binding's buttons in its place: "Bind Area to camera" and "Detach Area
//!   binding" (the Stage's `CAMERA_BIND` / `CAMERA_UNBIND`), "Edit Area binding" (the Areas tab).
//! - **The readout** "W × H × D" over "World pinned / Unpinned · Fixed depth".
//! - **The depth field and "Set depth"**, then one wrapping row of small buttons: "World pin"
//!   (the Stage's `WORLD_PIN_TOGGLE`), "Reset depth", "Width −" … "Height +" (the Stage's size
//!   steps), "Depth −" / "+", "X −" … "Z +" (the old Y is the height, Z the canvas's y), "Rotate
//!   X", "Rotate Y" (about the vertical), "Rotate Z".
//! - **"Material and attached light"**: its status (the light's driver, a local texture's state),
//!   the old buttons ("Next light driver" last) and fields, then the old local texture rows:
//!   "Browse texture…" (the interface's picker, for the edit panel: no path is typed or shown,
//!   the chosen file's name stands where the old path field was), "Import texture", "Retry
//!   missing texture", the library's credits, and the limits.
//! - **"Room and local placement"**: for a Room, its name, its anchors ("Add floor proxy" …),
//!   "Reset room placement" and its ambient light; for a Room's member, its anchor role, its place
//!   in the Room's frame and "Detach from room"; for any other element, "Make this Sand a room".
//!
//! The flags come from the Stage (`ItemControls::placement`); depth, position, orientation, material
//! and light are the saved scene's, read and changed through the Program's
//! `lince_component_hosts::ItemPlacement` (none installed: only the Stage's rows show).

use super::ItemControls;
use super::Subject;
use crate::areas::Areas;
use lince_component_hosts::{
    AppearanceFields, ItemFacts, ItemPlacement, LightFacts, MaterialFacts, PlacementEdit,
    RoomAnchor, RoomChoice, RoomFacts,
};
use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::{NodeIdx, NodeKind};
use lince_content::style::{Align, LayoutStyle, Sizing, Visual};
use lince_content::vocab::{FileMode, FileScope, ItemId, command};
use lince_content::world::{ShellEvent, World};
use lince_controls::look::{self, INK, SMALL};
use std::rc::Rc;
use std::sync::Arc;

/// The old steps: a move 20 units, a depth step 10, a turn an eighth of a circle.
pub const MOVE_STEP: f64 = 20.0;
pub const DEPTH_STEP: f64 = 10.0;
pub const TURN: f64 = std::f64::consts::FRAC_PI_4;
/// The old buttons' padding and the gaps of their wrapping row.
const PAD: f32 = 6.0;
const GAP: f32 = 4.0;
/// The old section heading, its status and its note.
const HEADING: f32 = 15.0;
const NOTE: f32 = 12.0;
/// The old fields: at least 32 high, at most 160 characters.
const FIELD_H: f32 = 32.0;
const FIELD_CHARS: usize = 160;

pub const MATERIAL: &str = "Material and attached light";
pub const ROOM: &str = "Room and local placement";
/// The old Area binding's buttons (a drawn Area's, in place of "Follow slope").
pub const BIND: &str = "Bind Area to camera";
pub const DETACH: &str = "Detach Area binding";
pub const EDIT_BINDING: &str = "Edit Area binding";
pub const LIMITS: &str = "Limits: 64 material surfaces, 8 lights, 2 shadow lights; shadow maps share the highest active quality. Drivers use this Sand's shader task/progress mapping. Text stays unlit.";
/// The old local texture rows.
pub const TEXTURE: &str = "Local texture (PNG / JPEG / WebP, ≤8 MiB)";
pub const BROWSE: &str = "Browse texture…";
pub const IMPORT: &str = "Import texture";
pub const RETRY: &str = "Retry missing texture";
/// The library the local texture rows credit, as the old did (Bevy, the old engine, is not used).
pub const CREDITS: &[(&str, &str, &str)] = &[(
    "Image",
    "The image-rs developers",
    include_str!("../../licenses/image-MIT.txt"),
)];

/// An old Item controls button: the panel background in the control border, 6 px inside, a
/// 13 px label.
fn small(w: &mut World, parent: NodeIdx, name: &str, f: impl Fn(&mut World) + 'static) -> NodeIdx {
    let n = w.label(
        parent,
        LayoutStyle::default().pad(PAD),
        look::text(SMALL, INK),
        name,
    );
    w.set_visual(n, look::control_visual());
    look::make_button(w, n, Some(name.into()), f);
    n
}

/// The section for element `item` under `page`.
pub fn section(w: &mut World, page: NodeIdx, t: &Rc<ItemControls>, item: ItemId) {
    let host = w.ext::<ItemPlacement>().map(|h| (*h).clone());
    let area = w.ext::<Areas>().is_some_and(|a| a.entry(item).is_some());
    let col = look::column(w, page, GAP);
    let placement = t.placement;
    let flags = move |w: &mut World| w.get(placement).filter(|s| s.item == item);
    if !area {
        let slope = w.bound_label(
            col,
            LayoutStyle::default().pad(PAD),
            look::text(SMALL, INK),
            move |w| {
                Arc::from(if flags(w).is_some_and(|s| s.has(Subject::FOLLOW_SLOPE)) {
                    "Follow slope: on"
                } else {
                    "Follow slope: off"
                })
            },
        );
        w.set_visual(slope, look::control_visual());
        look::make_button(w, slope, Some("Follow slope".into()), |w| {
            w.stage_command(command::FOLLOW_SLOPE_TOGGLE)
        });
    } else {
        for (name, cmd) in [
            (BIND, command::CAMERA_BIND),
            (DETACH, command::CAMERA_UNBIND),
        ] {
            small(w, col, name, move |w| w.stage_command(cmd));
        }
        let tab = t.panel.tab;
        small(w, col, EDIT_BINDING, move |w| {
            w.set(tab, crate::edit::Tab::Areas)
        });
    }
    if let Some(h) = host.clone() {
        w.on_shell(Rc::new(move |w: &mut World, ev: &ShellEvent| {
            if matches!(ev, ShellEvent::TextureFailed { .. }) {
                (h.read)(w, item);
            }
        }));
    }
    let facts = host.as_ref().map(|h| h.facts);
    let depth_of = move |w: &mut World| {
        facts
            .and_then(|f| w.get(f))
            .filter(|f| f.item == item)
            .map(|f| f.depth)
    };
    look::value_label(
        w,
        col,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        SMALL,
        INK,
        "Item dimensions",
        move |w| {
            let [width, height] = w.item_size(item);
            let depth = depth_of(w).map_or_else(|| "…".to_string(), |d| format!("{d:.0}"));
            let pinned = if flags(w).is_some_and(|s| s.has(Subject::WORLD_PINNED)) {
                "World pinned"
            } else {
                "Unpinned"
            };
            format!("{width:.0} × {height:.0} × {depth}\n{pinned} · Fixed depth").into()
        },
    );
    let Some(host) = host else {
        steps(w, col, None, item);
        return;
    };
    (host.read)(w, item);
    let field_box = look::column(w, col, GAP);
    let h = host.clone();
    let depth = w.memo(move |w| depth_of(w).map(f64::to_bits));
    w.effect(move |w| {
        let depth = w.read(depth).map(f64::from_bits);
        let h = h.clone();
        w.untrack(|w| {
            let field = look::input(
                w,
                field_box,
                LayoutStyle::default().w(Sizing::Fill(1.0)).min_h(FIELD_H),
                "Depth",
                &depth.map_or_else(String::new, |d| d.to_string()),
                FIELD_CHARS,
            );
            small(
                w,
                field_box,
                "Set depth",
                move |w| match look::field_text(w, field).parse::<f64>() {
                    Ok(d) => (h.edit)(w, item, PlacementEdit::Depth(d)),
                    Err(_) => w.set(h.status, "Depth must be between 1 and 100000.".into()),
                },
            );
        });
    });
    steps(w, col, Some(&host), item);
    appearance(w, col, &host, item, t.panel.item.get());
    rooms(w, col, &host, item);
}

/// The old wrapping row of steps.
fn steps(w: &mut World, col: NodeIdx, host: Option<&ItemPlacement>, item: ItemId) {
    let row = w.node(
        col,
        NodeKind::Box,
        LayoutStyle::wrap()
            .w(Sizing::Fill(1.0))
            .gaps(GAP, GAP)
            .align(Align::Start, Align::Centre),
        Visual::NONE,
    );
    small(w, row, "World pin", |w| {
        w.stage_command(command::WORLD_PIN_TOGGLE)
    });
    let edit = |w: &mut World, row: NodeIdx, name: &str, e: PlacementEdit| {
        if let Some(h) = host {
            let f = h.edit.clone();
            small(w, row, name, move |w| f(w, item, e.clone()));
        }
    };
    edit(w, row, "Reset depth", PlacementEdit::DepthReset);
    for (name, cmd) in [
        ("Width −", command::ITEM_WIDTH_SHRINK),
        ("Width +", command::ITEM_WIDTH_GROW),
        ("Height −", command::ITEM_HEIGHT_SHRINK),
        ("Height +", command::ITEM_HEIGHT_GROW),
    ] {
        small(w, row, name, move |w| w.stage_command(cmd));
    }
    edit(w, row, "Depth −", PlacementEdit::DepthStep(-DEPTH_STEP));
    edit(w, row, "Depth +", PlacementEdit::DepthStep(DEPTH_STEP));
    for (name, by) in [
        ("X −", [-MOVE_STEP, 0.0, 0.0]),
        ("X +", [MOVE_STEP, 0.0, 0.0]),
        ("Y −", [0.0, 0.0, -MOVE_STEP]),
        ("Y +", [0.0, 0.0, MOVE_STEP]),
        ("Z −", [0.0, -MOVE_STEP, 0.0]),
        ("Z +", [0.0, MOVE_STEP, 0.0]),
    ] {
        edit(w, row, name, PlacementEdit::Move(by));
    }
    for (name, axis) in [("Rotate X", 0), ("Rotate Y", 2), ("Rotate Z", 1)] {
        edit(w, row, name, PlacementEdit::Rotate(axis, TURN));
    }
}

/// Numbers separated by commas or spaces, exactly `n` of them (the old `number_list`).
fn numbers(s: &str, n: usize) -> Result<Vec<f64>, Arc<str>> {
    let v = s
        .split([',', ' '])
        .filter(|p| !p.is_empty())
        .map(|p| p.parse::<f64>().ok().filter(|v| v.is_finite()))
        .collect::<Option<Vec<f64>>>()
        .ok_or_else(|| Arc::<str>::from("Enter finite numeric values separated by commas."))?;
    if v.len() != n {
        return Err(format!("Enter exactly {n} numbers.").into());
    }
    Ok(v)
}

fn list<T: ToString>(v: &[T]) -> String {
    v.iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(", ")
}

/// The old status lines.
fn status(f: Option<&ItemFacts>) -> String {
    let m = f.and_then(|f| f.material.as_ref());
    let l = f.and_then(|f| f.light.as_ref());
    let shadows = l.map_or("None", |l| match l.shadow {
        None => "Disabled",
        Some(256) => "Low",
        Some(512) => "Medium",
        Some(_) => "High",
    });
    let mut text = format!(
        "Material: {}\nTexture: {}; cast: {}; receive: {}\nLight: {}; shadows: {shadows}; driver: {}",
        m.map_or("disabled", |m| if m.lit { "lit" } else { "unlit" }),
        m.map_or("None", |m| m.texture.as_ref()),
        m.is_some_and(|m| m.cast_shadows),
        m.is_some_and(|m| m.receive_shadows),
        if l.is_some_and(|l| l.enabled) {
            "enabled"
        } else {
            "disabled"
        },
        l.map_or("None", |l| l.drive.as_ref()),
    );
    if let Some(why) = m.and_then(|m| m.texture_status.as_deref()) {
        text.push('\n');
        text.push_str(why);
    }
    text
}

/// "Material and attached light": the status, the old buttons, the fields and "Apply", the local
/// texture rows (the picker asked for `requester`, the edit panel) and the limits.
fn appearance(w: &mut World, col: NodeIdx, host: &ItemPlacement, item: ItemId, requester: ItemId) {
    look::label(w, col, HEADING, INK, MATERIAL);
    let facts = host.facts;
    let mine = move |w: &mut World| w.get(facts).filter(|f| f.item == item);
    look::value_label(
        w,
        col,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        SMALL,
        INK,
        "Material and light status",
        move |w| status(mine(w).as_deref()).into(),
    );
    let (refused, notice) = (host.status, look::column(w, col, GAP));
    w.effect(move |w| {
        let text = w.get(refused);
        if !text.is_empty() {
            w.untrack(|w| {
                look::status(w, notice, "Material and light refusal", move |_| {
                    text.clone()
                })
            });
        }
    });
    for (name, e) in [
        ("Enable material", PlacementEdit::EnableMaterial),
        ("Disable material", PlacementEdit::DisableMaterial),
        ("Reset material", PlacementEdit::ResetMaterial),
        ("Toggle lit / unlit", PlacementEdit::ToggleLit),
        ("Next texture preset", PlacementEdit::NextTexture),
        ("Toggle cast shadows", PlacementEdit::ToggleCast),
        ("Toggle receive shadows", PlacementEdit::ToggleReceive),
        ("Enable attached light", PlacementEdit::EnableLight),
        ("Disable attached light", PlacementEdit::DisableLight),
        ("Reset attached light", PlacementEdit::ResetLight),
        ("Next shadow quality", PlacementEdit::NextShadow),
        ("Next light driver", PlacementEdit::NextLightDrive),
    ] {
        let f = host.edit.clone();
        look::button(w, col, name, move |w| f(w, item, e.clone()));
    }
    let fields = look::column(w, col, GAP);
    let h = host.clone();
    let looks = w.memo(move |w| {
        mine(w)
            .map(|f| (f.material.clone(), f.light.clone()))
            .unwrap_or_default()
    });
    w.effect(move |w| {
        let (m, l) = w.read(looks);
        let h = h.clone();
        w.untrack(|w| fields_of(w, fields, &h, item, m, l));
    });
    texture(w, col, host, item, requester);
    look::paragraph(w, col, NOTE, INK, LIMITS);
}

/// The old local texture rows: the picture is chosen through the interface's picker (a grant,
/// never a path), its name shown where the old path field was; "Import texture" makes it the
/// element's material's texture, "Retry missing texture" loads it again; the credits.
fn texture(w: &mut World, col: NodeIdx, host: &ItemPlacement, item: ItemId, requester: ItemId) {
    look::label(w, col, SMALL, INK, TEXTURE);
    let chosen = w.signal(None::<(Arc<str>, Arc<str>)>);
    look::value_label(
        w,
        col,
        LayoutStyle::default().w(Sizing::Fill(1.0)).min_h(FIELD_H),
        SMALL,
        INK,
        "Local material texture",
        move |w| {
            w.get(chosen)
                .map_or_else(|| Arc::from("No texture chosen"), |(_, name)| name)
        },
    );
    let asked = w.signal(false);
    let refused = host.status;
    w.on_shell(Rc::new(move |w, ev| match ev {
        ShellEvent::FileGranted { item: i, grants }
            if *i == requester && w.peek(asked) == Some(true) =>
        {
            w.set(asked, false);
            if let Some(g) = grants.first() {
                w.set(
                    chosen,
                    Some((Arc::from(g.source.as_ref()), Arc::from(g.name.as_ref()))),
                );
            }
        }
        ShellEvent::FileRefused { item: i, reason }
            if *i == requester && w.peek(asked) == Some(true) =>
        {
            w.set(asked, false);
            w.set(refused, Arc::from(reason.as_ref()));
        }
        _ => {}
    }));
    look::button(w, col, BROWSE, move |w| {
        if w.peek(asked) != Some(true) {
            w.set(asked, true);
            w.pick_file(requester, FileMode::Read, FileScope::File, false);
        }
    });
    let f = host.edit.clone();
    look::button(w, col, IMPORT, move |w| match w.peek(chosen).flatten() {
        Some((source, name)) => f(w, item, PlacementEdit::ImportTexture { source, name }),
        None => w.set(
            refused,
            Arc::from("Choose a texture with Browse texture… first."),
        ),
    });
    let f = host.edit.clone();
    look::button(w, col, RETRY, move |w| {
        f(w, item, PlacementEdit::RetryTexture)
    });
    credits(w, col, CREDITS);
}

/// The old "Licenses" of a panel (`sand_panel::credits`): a button that shows one card per
/// library, 240 high (its name and "+"; pressed, its authors and licence).
fn credits(
    w: &mut World,
    col: NodeIdx,
    entries: &'static [(&'static str, &'static str, &'static str)],
) {
    const NAME: f32 = 16.0;
    const TEXT: f32 = 14.0;
    const HEIGHT: f32 = 240.0;
    let open = w.signal(false);
    let shown = |on: bool| {
        LayoutStyle::column()
            .w(Sizing::Fill(1.0))
            .h(Sizing::Fixed(if on { HEIGHT } else { 0.0 }))
            .scroll_y()
            .gap(look::PANEL_GAP)
    };
    let area = w.node(col, NodeKind::Scroll, shown(false), Visual::NONE);
    look::button(w, col, look::tr(look::Tr::Licenses), move |w| {
        let next = !w.peek(open).unwrap_or(false);
        w.set(open, next);
    });
    w.effect(move |w| {
        let on = w.get(open);
        w.untrack(|w| w.set_layout(area, shown(on)));
        if !on {
            return;
        }
        w.untrack(|w| {
            for &(name, author, licence) in entries {
                let section = w.node(
                    area,
                    NodeKind::Box,
                    LayoutStyle::column()
                        .w(Sizing::Fill(1.0))
                        .gap(look::PANEL_GAP),
                    Visual::NONE,
                );
                let card = w.node(
                    section,
                    NodeKind::Box,
                    LayoutStyle::row()
                        .w(Sizing::Fill(1.0))
                        .pad(look::PANEL_PAD)
                        .gap(look::PANEL_GAP)
                        .align(Align::Start, Align::Centre),
                    Visual {
                        fill: look::PANEL,
                        ..look::button_visual()
                    },
                );
                w.label(
                    card,
                    LayoutStyle::default().w(Sizing::Fill(1.0)),
                    look::text(NAME, INK),
                    name,
                );
                let expanded = w.signal(false);
                w.bound_label(
                    card,
                    LayoutStyle::default(),
                    look::text(NAME, INK),
                    move |w| {
                        if w.get(expanded) {
                            "−".into()
                        } else {
                            "+".into()
                        }
                    },
                );
                look::make_button(w, card, Some(name.into()), move |w| {
                    let next = !w.peek(expanded).unwrap_or(false);
                    w.set(expanded, next);
                });
                let body = w.node(
                    section,
                    NodeKind::Box,
                    LayoutStyle::column()
                        .w(Sizing::Fill(1.0))
                        .pad_xy(look::BUTTON_PAD[0], 4.0),
                    Visual::NONE,
                );
                w.effect(move |w| {
                    if w.get(expanded) {
                        w.untrack(|w| {
                            look::paragraph(w, body, TEXT, INK, &format!("{author}\n\n{licence}"))
                        });
                    }
                });
            }
        });
    });
}

fn fields_of(
    w: &mut World,
    col: NodeIdx,
    host: &ItemPlacement,
    item: ItemId,
    m: Option<MaterialFacts>,
    l: Option<LightFacts>,
) {
    let (colour, repeat, rough, metal, emit) = m
        .as_ref()
        .map_or(([0.4, 0.4, 0.45, 1.0], 1.0, 0.65, 0.0, 0.0), |m| {
            (m.colour, m.repeat, m.roughness, m.metallic, m.emissive)
        });
    let (offset, rgb, intensity, range) = l
        .as_ref()
        .map_or(([0.0, 0.0, 120.0], [1.0; 3], 8000.0, 1000.0), |l| {
            (l.offset, l.colour, l.intensity, l.range)
        });
    let values = [
        ("Backing RGBA (each 0–1)", list(&colour)),
        ("Texture repeat XY (0.25–64)", list(&[repeat, repeat])),
        ("Roughness (0.089–1)", rough.to_string()),
        ("Metalness (0–1)", metal.to_string()),
        ("Emission (0–32)", emit.to_string()),
        (
            "Light local XYZ (±100000)",
            list(&[offset[0], offset[2], offset[1]]),
        ),
        ("Light RGB (each 0–1)", list(&rgb)),
        ("Light intensity (0–100000 lm)", intensity.to_string()),
        ("Light range (1–100000)", range.to_string()),
    ];
    let mut inputs = Vec::with_capacity(values.len());
    for (caption, value) in &values {
        look::label(w, col, SMALL, INK, caption);
        inputs.push(look::input(
            w,
            col,
            LayoutStyle::default().w(Sizing::Fill(1.0)).min_h(FIELD_H),
            caption,
            value,
            FIELD_CHARS,
        ));
    }
    let h = host.clone();
    look::button(w, col, "Apply material and light fields", move |w| {
        let read = |w: &World, k: usize, n: usize| numbers(&look::field_text(w, inputs[k]), n);
        let fields = (|| -> Result<AppearanceFields, Arc<str>> {
            let c = read(w, 0, 4)?;
            let r = read(w, 1, 2)?;
            let o = read(w, 5, 3)?;
            let rgb = read(w, 6, 3)?;
            Ok(AppearanceFields {
                colour: [c[0] as f32, c[1] as f32, c[2] as f32, c[3] as f32],
                repeat: r[0] as f32,
                roughness: read(w, 2, 1)?[0] as f32,
                metallic: read(w, 3, 1)?[0] as f32,
                emissive: read(w, 4, 1)?[0] as f32,
                light_offset: [o[0], o[2], o[1]],
                light_colour: [rgb[0] as f32, rgb[1] as f32, rgb[2] as f32],
                light_intensity: read(w, 7, 1)?[0] as f32,
                light_range: read(w, 8, 1)?[0] as f32,
            })
        })();
        match fields {
            Ok(f) => (h.edit)(w, item, PlacementEdit::Fields(Box::new(f))),
            Err(e) => w.set(h.status, e),
        }
    });
}

/// A number as the old fields showed it, to a thousandth (no "-0").
fn shown(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0 + 0.0
}

/// "Room and local placement": the rows of the element as a Room, as a Room's member, or made a
/// Room, built again when the scene's Room changes (the old `rooms::controls`).
fn rooms(w: &mut World, col: NodeIdx, host: &ItemPlacement, item: ItemId) {
    look::label(w, col, SMALL, INK, ROOM);
    let facts = host.facts;
    let room = w.memo(move |w| {
        w.get(facts)
            .filter(|f| f.item == item)
            .map(|f| (f.room.clone(), f.room_choices.clone()))
    });
    let rows = look::column(w, col, GAP);
    let h = host.clone();
    let page = w.signal(0usize);
    w.effect(move |w| {
        let Some((room, choices)) = w.read(room) else {
            return;
        };
        let at = w.get(page);
        let h = h.clone();
        w.untrack(|w| {
            room_rows(w, rows, &h, item, room);
            room_parents(w, rows, &h, item, &choices, at, page);
        });
    });
}

/// The old room parents: "Parent to" a Room of the workspace, "Align with" one of its anchors.
fn room_parents(
    w: &mut World,
    col: NodeIdx,
    host: &ItemPlacement,
    item: ItemId,
    choices: &[RoomChoice],
    at: usize,
    page: Signal<usize>,
) {
    if choices.is_empty() {
        return;
    }
    look::label(
        w,
        col,
        SMALL,
        INK,
        "Parent keeps the current position. Align moves this Sand and its group onto the anchor. Adjust local XYZ and rotation afterwards.",
    );
    let pages = choices.len().div_ceil(PARENTS_PAGE).max(1);
    for c in choices
        .iter()
        .skip((at % pages) * PARENTS_PAGE)
        .take(PARENTS_PAGE)
    {
        let f = host.edit.clone();
        let e = match c.anchor {
            None => PlacementEdit::JoinRoom { room: c.room },
            Some(anchor) => PlacementEdit::AlignWith {
                room: c.room,
                anchor,
            },
        };
        let caption = format!(
            "{} {}",
            if c.anchor.is_some() {
                "Align with"
            } else {
                "Parent to"
            },
            c.caption
        );
        look::button(w, col, &caption, move |w| f(w, item, e.clone()));
    }
    if pages > 1 {
        look::button(w, col, "More room parents", move |w| {
            let n = w.get(page);
            w.set(page, n + 1)
        });
    }
}

/// Room parents a page.
const PARENTS_PAGE: usize = 8;

fn room_rows(
    w: &mut World,
    col: NodeIdx,
    host: &ItemPlacement,
    item: ItemId,
    room: Option<RoomFacts>,
) {
    let edit = |w: &mut World, name: &str, e: PlacementEdit| {
        let f = host.edit.clone();
        look::button(w, col, name, move |w| f(w, item, e.clone()));
    };
    let field = |w: &mut World, caption: &str, value: &str| {
        look::label(w, col, SMALL, INK, caption);
        look::input(
            w,
            col,
            LayoutStyle::default().w(Sizing::Fill(1.0)).min_h(FIELD_H),
            caption,
            value,
            FIELD_CHARS,
        )
    };
    match room {
        Some(RoomFacts::Room { name, ambient }) => {
            let input = field(w, "Room name", &name);
            let f = host.edit.clone();
            look::button(w, col, "Apply room name", move |w| {
                f(
                    w,
                    item,
                    PlacementEdit::RoomName(look::field_text(w, input).into()),
                )
            });
            look::label(w, col, SMALL, INK, "Room appearance");
            for (caption, anchor) in [
                ("Add floor proxy", RoomAnchor::Floor),
                ("Add wall proxy", RoomAnchor::Wall),
                ("Add desk anchor", RoomAnchor::Desk),
                ("Add computer anchor", RoomAnchor::Computer),
            ] {
                edit(w, caption, PlacementEdit::RoomAnchor(anchor));
            }
            edit(w, "Reset room placement", PlacementEdit::ResetRoom);
            edit(
                w,
                if ambient {
                    "Disable room ambient effects"
                } else {
                    "Enable room ambient effects"
                },
                PlacementEdit::ToggleAmbient,
            );
        }
        Some(RoomFacts::Member {
            role, local, turn, ..
        }) => {
            look::label(w, col, SMALL, INK, &format!("Anchor role: {role}"));
            edit(w, "Next room anchor role", PlacementEdit::NextRoomRole);
            let at = field(
                w,
                "Local position XYZ",
                &list(&[local[0], local[2], local[1]].map(shown)),
            );
            let angles = field(
                w,
                "Local rotation XYZ degrees",
                &list(&[turn[0], turn[2], turn[1]].map(shown)),
            );
            let h = host.clone();
            look::button(w, col, "Apply placement", move |w| {
                let read = (|| -> Result<PlacementEdit, Arc<str>> {
                    let p = numbers(&look::field_text(w, at), 3)?;
                    let r = numbers(&look::field_text(w, angles), 3)?;
                    Ok(PlacementEdit::RoomLocal {
                        local: [p[0], p[2], p[1]],
                        turn: [r[0], r[2], r[1]],
                    })
                })();
                match read {
                    Ok(e) => (h.edit)(w, item, e),
                    Err(e) => w.set(h.status, e),
                }
            });
            let read = host.read.clone();
            look::button(w, col, "Refresh placement fields", move |w| read(w, item));
            edit(w, "Reset local placement", PlacementEdit::ResetLocal);
            edit(w, "Detach from room", PlacementEdit::DetachRoom);
        }
        None => edit(w, "Make this Sand a room", PlacementEdit::MakeRoom),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn room_fields_show_numbers_to_a_thousandth_and_read_three_back() {
        assert_eq!(
            list(&[9.999_999_999, -0.000_000_1, 90.000_000_4].map(shown)),
            "10, 0, 90"
        );
        assert_eq!(numbers("10, 0 5", 3).ok(), Some(vec![10.0, 0.0, 5.0]));
        assert!(numbers("10, 0", 3).is_err(), "three numbers");
    }

    #[test]
    fn the_status_shows_the_lights_driver_and_a_textures_state() {
        let m = MaterialFacts {
            lit: true,
            texture: "Asset".into(),
            texture_status: Some("Texture unavailable".into()),
            colour: [1.0; 4],
            repeat: 1.0,
            roughness: 0.65,
            metallic: 0.0,
            emissive: 0.0,
            cast_shadows: true,
            receive_shadows: false,
        };
        let l = LightFacts {
            enabled: true,
            offset: [0.0; 3],
            colour: [1.0; 3],
            intensity: 8000.0,
            range: 1000.0,
            shadow: Some(512),
            drive: "Progress".into(),
        };
        let f = ItemFacts {
            item: 1,
            depth: 10.0,
            material: Some(m),
            light: Some(l),
            room: None,
            room_choices: Vec::new(),
        };
        assert_eq!(
            status(Some(&f)),
            "Material: lit\nTexture: Asset; cast: true; receive: false\nLight: enabled; shadows: Medium; driver: Progress\nTexture unavailable"
        );
        assert_eq!(
            status(None),
            "Material: disabled\nTexture: None; cast: false; receive: false\nLight: disabled; shadows: None; driver: None"
        );
    }
}
