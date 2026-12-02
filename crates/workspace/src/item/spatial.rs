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
//! - **"Material and attached light"**: its status, the old buttons and fields.
//!
//! The flags come from the Stage (`ItemControls::placement`); depth, position, orientation, material
//! and light are the saved scene's, read and changed through the Program's
//! `lince_component_hosts::ItemPlacement` (none installed: only the Stage's rows show).

use super::ItemControls;
use super::Subject;
use crate::areas::Areas;
use lince_content::reactive::RtExt;
use lince_content::rows::{NodeIdx, NodeKind};
use lince_content::style::{Align, LayoutStyle, Sizing, Visual};
use lince_content::vocab::{command, ItemId};
use lince_content::world::World;
use lince_controls::look::{self, INK, SMALL};
use lince_component_hosts::{AppearanceFields, ItemFacts, ItemPlacement, LightFacts, MaterialFacts, PlacementEdit};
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
/// The old Area binding's buttons (a drawn Area's, in place of "Follow slope").
pub const BIND: &str = "Bind Area to camera";
pub const DETACH: &str = "Detach Area binding";
pub const EDIT_BINDING: &str = "Edit Area binding";
pub const LIMITS: &str = "Limits: 64 material surfaces, 8 lights, 2 shadow lights; shadow maps share the highest active quality. Text stays unlit.";

/// An old Item controls button: the panel background in the control border, 6 px inside, a
/// 13 px label.
fn small(w: &mut World, parent: NodeIdx, name: &str, f: impl Fn(&mut World) + 'static) -> NodeIdx {
    let n = w.label(parent, LayoutStyle::default().pad(PAD), look::text(SMALL, INK), name);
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
        let slope = w.bound_label(col, LayoutStyle::default().pad(PAD), look::text(SMALL, INK), move |w| Arc::from(if flags(w).is_some_and(|s| s.has(Subject::FOLLOW_SLOPE)) { "Follow slope: on" } else { "Follow slope: off" }));
        w.set_visual(slope, look::control_visual());
        look::make_button(w, slope, Some("Follow slope".into()), |w| w.stage_command(command::FOLLOW_SLOPE_TOGGLE));
    } else {
        // The old Area binding: the drawn Area keeps its place relative to the camera (the
        // Stage's `CAMERA_BIND`), stays where it is (`CAMERA_UNBIND`), or is configured on the
        // edit panel's Areas tab, in place of the old binding editor.
        for (name, cmd) in [(BIND, command::CAMERA_BIND), (DETACH, command::CAMERA_UNBIND)] {
            small(w, col, name, move |w| w.stage_command(cmd));
        }
        let tab = t.panel.tab;
        small(w, col, EDIT_BINDING, move |w| w.set(tab, crate::edit::Tab::Areas));
    }
    // The readout: the size the Stage holds, the depth the scene holds.
    let facts = host.as_ref().map(|h| h.facts);
    let depth_of = move |w: &mut World| facts.and_then(|f| w.get(f)).filter(|f| f.item == item).map(|f| f.depth);
    look::value_label(w, col, LayoutStyle::default().w(Sizing::Fill(1.0)), SMALL, INK, "Item dimensions", move |w| {
        let [width, height] = w.item_size(item);
        let depth = depth_of(w).map_or_else(|| "…".to_string(), |d| format!("{d:.0}"));
        let pinned = if flags(w).is_some_and(|s| s.has(Subject::WORLD_PINNED)) { "World pinned" } else { "Unpinned" };
        format!("{width:.0} × {height:.0} × {depth}\n{pinned} · Fixed depth").into()
    });
    let Some(host) = host else {
        steps(w, col, None, item);
        return;
    };
    (host.read)(w, item);
    // The depth field, filled when the scene answers.
    let field_box = look::column(w, col, GAP);
    let h = host.clone();
    // Built again only when the depth changes (not at every answer).
    let depth = w.memo(move |w| depth_of(w).map(f64::to_bits));
    w.effect(move |w| {
        let depth = w.read(depth).map(f64::from_bits);
        let h = h.clone();
        w.untrack(|w| {
            let field = look::input(w, field_box, LayoutStyle::default().w(Sizing::Fill(1.0)).min_h(FIELD_H), "Depth", &depth.map_or_else(String::new, |d| d.to_string()), FIELD_CHARS);
            small(w, field_box, "Set depth", move |w| match look::field_text(w, field).parse::<f64>() {
                Ok(d) => (h.edit)(w, item, PlacementEdit::Depth(d)),
                Err(_) => w.set(h.status, "Depth must be between 1 and 100000.".into()),
            });
        });
    });
    steps(w, col, Some(&host), item);
    appearance(w, col, &host, item);
}

/// The old wrapping row of steps.
fn steps(w: &mut World, col: NodeIdx, host: Option<&ItemPlacement>, item: ItemId) {
    let row = w.node(col, NodeKind::Box, LayoutStyle::wrap().w(Sizing::Fill(1.0)).gaps(GAP, GAP).align(Align::Start, Align::Centre), Visual::NONE);
    small(w, row, "World pin", |w| w.stage_command(command::WORLD_PIN_TOGGLE));
    let edit = |w: &mut World, row: NodeIdx, name: &str, e: PlacementEdit| {
        if let Some(h) = host {
            let f = h.edit.clone();
            small(w, row, name, move |w| f(w, item, e.clone()));
        }
    };
    edit(w, row, "Reset depth", PlacementEdit::DepthReset);
    for (name, cmd) in [("Width −", command::ITEM_WIDTH_SHRINK), ("Width +", command::ITEM_WIDTH_GROW), ("Height −", command::ITEM_HEIGHT_SHRINK), ("Height +", command::ITEM_HEIGHT_GROW)] {
        small(w, row, name, move |w| w.stage_command(cmd));
    }
    edit(w, row, "Depth −", PlacementEdit::DepthStep(-DEPTH_STEP));
    edit(w, row, "Depth +", PlacementEdit::DepthStep(DEPTH_STEP));
    // The old axes: X across, Y the height, Z the canvas's y.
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
    let v = s.split([',', ' ']).filter(|p| !p.is_empty()).map(|p| p.parse::<f64>().ok().filter(|v| v.is_finite())).collect::<Option<Vec<f64>>>().ok_or_else(|| Arc::<str>::from("Enter finite numeric values separated by commas."))?;
    if v.len() != n {
        return Err(format!("Enter exactly {n} numbers.").into());
    }
    Ok(v)
}

fn list<T: ToString>(v: &[T]) -> String {
    v.iter().map(ToString::to_string).collect::<Vec<_>>().join(", ")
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
    format!(
        "Material: {}\nTexture: {}; cast: {}; receive: {}\nLight: {}; shadows: {shadows}",
        m.map_or("disabled", |m| if m.lit { "lit" } else { "unlit" }),
        m.map_or("None", |m| m.texture.as_ref()),
        m.is_some_and(|m| m.cast_shadows),
        m.is_some_and(|m| m.receive_shadows),
        if l.is_some_and(|l| l.enabled) { "enabled" } else { "disabled" },
    )
}

/// "Material and attached light": the status, the old buttons, the fields and "Apply".
fn appearance(w: &mut World, col: NodeIdx, host: &ItemPlacement, item: ItemId) {
    look::label(w, col, HEADING, INK, MATERIAL);
    let facts = host.facts;
    let mine = move |w: &mut World| w.get(facts).filter(|f| f.item == item);
    look::value_label(w, col, LayoutStyle::default().w(Sizing::Fill(1.0)), SMALL, INK, "Material and light status", move |w| status(mine(w).as_deref()).into());
    // A refusal, taking no room while there is none (the old reported it as a notice).
    let (refused, notice) = (host.status, look::column(w, col, GAP));
    w.effect(move |w| {
        let text = w.get(refused);
        if !text.is_empty() {
            w.untrack(|w| look::status(w, notice, "Material and light refusal", move |_| text.clone()));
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
    ] {
        let f = host.edit.clone();
        look::button(w, col, name, move |w| f(w, item, e.clone()));
    }
    // The fields, filled again when the scene's material or light changes.
    let fields = look::column(w, col, GAP);
    let h = host.clone();
    let looks = w.memo(move |w| mine(w).map(|f| (f.material.clone(), f.light.clone())).unwrap_or_default());
    w.effect(move |w| {
        let (m, l) = w.read(looks);
        let h = h.clone();
        w.untrack(|w| fields_of(w, fields, &h, item, m, l));
    });
    look::paragraph(w, col, NOTE, INK, LIMITS);
}

fn fields_of(w: &mut World, col: NodeIdx, host: &ItemPlacement, item: ItemId, m: Option<MaterialFacts>, l: Option<LightFacts>) {
    // The old defaults show while there is no material or light.
    let (colour, repeat, rough, metal, emit) = m.as_ref().map_or(([0.4, 0.4, 0.45, 1.0], 1.0, 0.65, 0.0, 0.0), |m| (m.colour, m.repeat, m.roughness, m.metallic, m.emissive));
    let (offset, rgb, intensity, range) = l.as_ref().map_or(([0.0, 0.0, 120.0], [1.0; 3], 8000.0, 1000.0), |l| (l.offset, l.colour, l.intensity, l.range));
    let values = [
        ("Backing RGBA (each 0–1)", list(&colour)),
        ("Texture repeat XY (0.25–64)", list(&[repeat, repeat])),
        ("Roughness (0.089–1)", rough.to_string()),
        ("Metalness (0–1)", metal.to_string()),
        ("Emission (0–32)", emit.to_string()),
        // The old local XYZ: Y is the height.
        ("Light local XYZ (±100000)", list(&[offset[0], offset[2], offset[1]])),
        ("Light RGB (each 0–1)", list(&rgb)),
        ("Light intensity (0–100000 lm)", intensity.to_string()),
        ("Light range (1–100000)", range.to_string()),
    ];
    let mut inputs = Vec::with_capacity(values.len());
    for (caption, value) in &values {
        look::label(w, col, SMALL, INK, caption);
        inputs.push(look::input(w, col, LayoutStyle::default().w(Sizing::Fill(1.0)).min_h(FIELD_H), caption, value, FIELD_CHARS));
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
