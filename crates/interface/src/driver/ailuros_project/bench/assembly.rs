//! One assembly of the bench in two views (Workbench, the second "Start with a blank bench"
//! checkbox): a flat overhead view and a 3D view, both at physical scale.
//!
//! **One assembly, two cameras.** [`assemble`] reads the project's own board
//! (`bench/layout.json`), its contact table (`bench/contacts.csv`) and the packages of the sheet's
//! projection ([`super::super::circuit::bound`]) into one model in millimetres. Both views draw
//! that same model; each keeps a [`Camera`] of its own. Panning, zooming, orbiting, framing the
//! selection, seeing through a body and switching between the views change a camera and nothing
//! else: the selection lives in the session and the circuit in its sources, and neither is
//! written here.
//!
//! **One identity in every view.** A press on a body selects its occurrence, the binding
//! occurrence key a scene placement holds ([`part_ref`]); a press on a hole selects
//! `ObjectKey::Contact`. The Assembly view's picks answer with the same functions
//! ([`picked_ref`]), and every view marks the selection through [`selected_parts`] and
//! [`assembly_marks`], so a selection made in one is shown in the others; the sheet keeps
//! `SheetPin`.
//!
//! **Physical scale.** Both views are orthographic: one millimetre is the same number of pixels
//! everywhere in the picture, said in `Bench view status` with the length of the scale bar drawn
//! in the corner.
//!
//! **Inexpensive bodies.** No detailed solid is linked to a bench part in this project format, so
//! each part is a box sized from its package: the extent of the footprint's pads as the sheet's
//! projection places them. A part the sheet gives no package for is sized from its lead holes.
//! Every dimension that is not read from a source is listed in `Assumed dimensions`, and `Fit`
//! leaves a precise fit claim open.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::rc::Rc;
use std::sync::Arc;

use lince_ailuros_project::ProjectId;
use lince_ailuros_project::bench::{Contacts, LayoutDoc, Surface};
use lince_ailuros_project::bindings::Bindings;
use lince_ailuros_project::objects::{Discipline, ObjectKey, ObjectRef};
use lince_ailuros_project::session::Session;
use lince_content::image::ImageFit;
use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::{NodeIdx, Role, Semantics, ValueHandler, ValueSpec, WheelHandler};
use lince_content::style::{LayoutStyle, Visual};
use lince_content::world::World;
use lince_controls::look;
use lince_ecad::kicad::circuit::{ProjectSheet, SheetPart};

use crate::driver::ailuros_project::assembly::model::{BENCH, Pick, WorldBox};
use crate::driver::ailuros_project::circuit::kicad_files;
use crate::driver::ailuros_project::{Castle, Shared, value};

/// The size both views are drawn at, pixels.
pub(crate) const VIEW_W: u32 = 480;
pub(crate) const VIEW_H: u32 = 300;

/// The thickness of a solderless breadboard or a socket strip, assumed: the layout states none.
const BREADBOARD_MM: f64 = 8.5;
/// The thickness of a perfboard or stripboard, assumed: the usual 1.6 mm laminate.
const PERFBOARD_MM: f64 = 1.6;
/// A body's height, assumed: a footprint states no body height.
const BODY_HEIGHT_MM: f64 = 2.5;
/// How far a body sits above the board on its leads, assumed.
const STANDOFF_MM: f64 = 1.0;
/// The narrowest body drawn, so a single row of pads still has a visible box.
const MIN_WIDTH_MM: f64 = 1.0;
/// How high a jumper runs above the board between its two ends, assumed.
const JUMPER_RISE_MM: f64 = 1.5;

/// A point in millimetres: x along the board's numbered rows, y toward the board's top edge
/// (the layout's y turned upward), z out of the board's top face.
pub(crate) type V3 = [f64; 3];

fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn scale(a: V3, k: f64) -> V3 {
    [a[0] * k, a[1] * k, a[2] * k]
}
fn dot(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// A layout position, nm, as a point on the board's top face.
fn on_board(at: [i64; 2]) -> V3 {
    [at[0] as f64 / 1e6, -(at[1] as f64) / 1e6, 0.0]
}

/// A box: its centre, its half extents along its own axes, and its turn about z.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Cuboid {
    pub(crate) center: V3,
    pub(crate) half: V3,
    pub(crate) yaw: f64,
}

impl Cuboid {
    fn axes(&self) -> [V3; 3] {
        let (s, c) = self.yaw.sin_cos();
        [[c, s, 0.0], [-s, c, 0.0], [0.0, 0.0, 1.0]]
    }

    /// The eight corners, corner `i` taking the + side of axis `k` where bit `k` of `i` is set.
    fn corners(&self) -> [V3; 8] {
        let axes = self.axes();
        let mut out = [[0.0; 3]; 8];
        for (i, corner) in out.iter_mut().enumerate() {
            let mut p = self.center;
            for k in 0..3 {
                let sign = if i & (1 << k) != 0 { 1.0 } else { -1.0 };
                p = add(p, scale(axes[k], sign * self.half[k]));
            }
            *corner = p;
        }
        out
    }

    /// `p` in the box's own frame.
    fn local(&self, p: V3) -> V3 {
        let axes = self.axes();
        let r = sub(p, self.center);
        [dot(r, axes[0]), dot(r, axes[1]), dot(r, axes[2])]
    }

    /// Where a ray from `from` along `dir` first enters the box, if it does ahead of `from`.
    fn entered_by(&self, from: V3, dir: V3) -> Option<f64> {
        let axes = self.axes();
        let o = self.local(from);
        let d = [dot(dir, axes[0]), dot(dir, axes[1]), dot(dir, axes[2])];
        let (mut near, mut far) = (f64::NEG_INFINITY, f64::INFINITY);
        for k in 0..3 {
            if d[k].abs() < 1e-12 {
                if o[k].abs() > self.half[k] {
                    return None;
                }
                continue;
            }
            let (a, b) = ((-self.half[k] - o[k]) / d[k], (self.half[k] - o[k]) / d[k]);
            near = near.max(a.min(b));
            far = far.min(a.max(b));
        }
        (near <= far && far > 1e-9).then_some(near.max(0.0))
    }
}

/// A part's stand-in body.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Body {
    /// The part reference, as the contact table names it.
    pub(crate) part: String,
    /// Length along its leads, width across them, height.
    pub(crate) cuboid: Cuboid,
    /// What its length and width were read from.
    pub(crate) sized_from: String,
    /// Every dimension of it that no source states.
    pub(crate) assumed: Vec<String>,
}

/// The board itself.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Slab {
    pub(crate) cuboid: Cuboid,
    pub(crate) assumed: String,
}

/// The bench assembly in millimetres.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Assembly {
    pub(crate) board: String,
    pub(crate) slab: Option<Slab>,
    /// Every hole on the board's top face.
    pub(crate) holes: Vec<(String, V3)>,
    pub(crate) bodies: Vec<Body>,
    /// Each lead: its part, from its hole to where it meets its body.
    pub(crate) leads: Vec<(String, V3, V3)>,
    /// Each declared jumper: its part reference, its path and its insulation colour.
    pub(crate) jumpers: Vec<(String, Vec<V3>, [u8; 3])>,
    /// Each drawn jumper's two end holes, in pin order, by its part reference.
    pub(crate) jumper_ends: Vec<(String, [String; 2])>,
    /// Contact rows whose socket the board does not have.
    pub(crate) unplaced: Vec<String>,
}

impl Assembly {
    pub(crate) fn hole(&self, name: &str) -> Option<V3> {
        self.holes.iter().find(|(n, _)| n == name).map(|(_, p)| *p)
    }

    /// The jumper with an end in `hole`, and both of its ends.
    pub(crate) fn wire_of(&self, hole: &str) -> Option<(&str, &[String; 2])> {
        self.jumper_ends
            .iter()
            .find(|(_, ends)| ends.iter().any(|e| e == hole))
            .map(|(part, ends)| (part.as_str(), ends))
    }

    /// The body of the part with a lead in `hole`, if any.
    fn body_at(&self, hole: &str, contacts: &[(String, String)]) -> Option<&Body> {
        let part = contacts.iter().find(|(_, s)| s == hole).map(|(p, _)| p)?;
        self.bodies.iter().find(|b| &b.part == part)
    }
}

/// The extent of a part's package, mm, read from the pads of its footprint as the projection
/// places them: `(footprint, along x, along y)`.
fn package_extent(document: &lince_ecad::Document, part: &str) -> Option<(String, f64, f64)> {
    let design = document.design();
    let instance = design.instances.values().find(|i| i.label == part)?;
    let package = design.parts.get(&instance.part)?;
    let (mut lo, mut hi) = ([i64::MAX; 2], [i64::MIN; 2]);
    for terminal in package.terminals.values() {
        for contact in terminal.contacts() {
            let extent = contact.land.extent();
            for k in 0..2 {
                lo[k] = lo[k].min(contact.offset[k] - extent[k] / 2);
                hi[k] = hi[k].max(contact.offset[k] + extent[k] / 2);
            }
        }
    }
    (lo[0] <= hi[0] && lo[1] <= hi[1]).then(|| {
        (
            package.footprint.clone(),
            (hi[0] - lo[0]) as f64 / 1e6,
            (hi[1] - lo[1]) as f64 / 1e6,
        )
    })
}

/// The assembly the board, the contact table and the sheet's packages describe.
pub(crate) fn assemble(
    layout: &LayoutDoc,
    contacts: &Contacts,
    document: Option<&lince_ecad::Document>,
) -> Assembly {
    let pitch = layout.pitch_nm as f64 / 1e6;
    let mut out = Assembly {
        board: layout.board.clone(),
        holes: layout
            .holes
            .iter()
            .map(|(name, hole)| (name.clone(), on_board(hole.at)))
            .collect(),
        ..Assembly::default()
    };
    if !out.holes.is_empty() {
        let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
        for (_, p) in &out.holes {
            for k in 0..2 {
                lo[k] = lo[k].min(p[k] - pitch);
                hi[k] = hi[k].max(p[k] + pitch);
            }
        }
        let laminate = layout
            .holes
            .values()
            .filter(|h| h.surface == Surface::Perfboard)
            .count();
        let (thickness, what) = if laminate * 2 > layout.holes.len() {
            (PERFBOARD_MM, "a perfboard laminate")
        } else {
            (BREADBOARD_MM, "a solderless breadboard")
        };
        out.slab = Some(Slab {
            cuboid: Cuboid {
                center: [
                    (lo[0] + hi[0]) / 2.0,
                    (lo[1] + hi[1]) / 2.0,
                    -thickness / 2.0,
                ],
                half: [
                    (hi[0] - lo[0]) / 2.0,
                    (hi[1] - lo[1]) / 2.0,
                    thickness / 2.0,
                ],
                yaw: 0.0,
            },
            assumed: format!(
                "Board {}: slab {:.2} × {:.2} mm, the hole extent plus one pitch each side; \
                 thickness {thickness} mm assumed for {what}, as the layout states none",
                layout.board,
                hi[0] - lo[0],
                hi[1] - lo[1]
            ),
        });
    }
    let jumpers = layout.jumper_parts();
    let mut parts: Vec<&str> = contacts
        .rows()
        .iter()
        .map(|r| r.part.as_str())
        .filter(|p| !jumpers.contains(p))
        .collect();
    parts.sort_unstable();
    parts.dedup();
    for part in parts {
        let mut holes: Vec<V3> = Vec::new();
        for row in contacts.rows().iter().filter(|r| r.part == part) {
            match layout.holes.get(&row.socket) {
                Some(hole) => holes.push(on_board(hole.at)),
                None => out.unplaced.push(format!(
                    "{} sits in {}, which board {} does not have",
                    row.label(),
                    row.socket,
                    layout.board
                )),
            }
        }
        if holes.is_empty() {
            continue;
        }
        let n = holes.len() as f64;
        let mid = [
            holes.iter().map(|p| p[0]).sum::<f64>() / n,
            holes.iter().map(|p| p[1]).sum::<f64>() / n,
        ];
        let first = holes[0];
        let far = holes
            .iter()
            .copied()
            .max_by(|a, b| {
                let (da, db) = (sub(*a, first), sub(*b, first));
                dot(da, da).total_cmp(&dot(db, db))
            })
            .unwrap_or(first);
        let span = dot(sub(far, first), sub(far, first)).sqrt();
        let yaw = if span > 1e-9 {
            (far[1] - first[1]).atan2(far[0] - first[0])
        } else {
            0.0
        };
        let mut assumed = vec![
            format!("height {BODY_HEIGHT_MM} mm assumed: no source states a body height"),
            format!("standoff {STANDOFF_MM} mm above the board assumed"),
            format!("no detailed solid is linked to {part}; a box stands in for it"),
        ];
        let (length, width, sized_from) = match document.and_then(|d| package_extent(d, part)) {
            Some((footprint, x, y)) => {
                let width = x.min(y);
                if width < MIN_WIDTH_MM {
                    assumed.push(format!(
                        "width raised from {width:.2} mm to {MIN_WIDTH_MM} mm so the box is visible"
                    ));
                }
                (
                    x.max(y),
                    width.max(MIN_WIDTH_MM),
                    format!(
                        "the pad extent of its package {footprint}, {:.2} × {:.2} mm",
                        x.max(y),
                        x.min(y)
                    ),
                )
            }
            None => {
                assumed.push(format!(
                    "length and width assumed from its lead holes: the sheet gives no package \
                     for {part}"
                ));
                (
                    span + pitch,
                    pitch * 0.8,
                    "its lead holes, spanning one pitch beyond them".to_owned(),
                )
            }
        };
        let body = Body {
            part: part.to_owned(),
            cuboid: Cuboid {
                center: [mid[0], mid[1], STANDOFF_MM + BODY_HEIGHT_MM / 2.0],
                half: [length / 2.0, width / 2.0, BODY_HEIGHT_MM / 2.0],
                yaw,
            },
            sized_from,
            assumed,
        };
        // Each lead runs from its hole up to the nearest point of the body's underside.
        for hole in &holes {
            let local = body.cuboid.local(*hole);
            let clamped = [
                local[0].clamp(-body.cuboid.half[0], body.cuboid.half[0]),
                local[1].clamp(-body.cuboid.half[1], body.cuboid.half[1]),
            ];
            let axes = body.cuboid.axes();
            let meet = add(
                add(
                    [body.cuboid.center[0], body.cuboid.center[1], STANDOFF_MM],
                    scale(axes[0], clamped[0]),
                ),
                scale(axes[1], clamped[1]),
            );
            out.leads.push((part.to_owned(), *hole, meet));
        }
        out.bodies.push(body);
    }
    for jumper in layout.jumpers.values() {
        let Ok(ends) = contacts.ends_of(&jumper.part) else {
            out.unplaced.push(format!(
                "{} has no two ends in the contact table",
                jumper.part
            ));
            continue;
        };
        let (Some(a), Some(b)) = (layout.holes.get(&ends[0]), layout.holes.get(&ends[1])) else {
            out.unplaced.push(format!(
                "{} ends in a hole the board does not have",
                jumper.part
            ));
            continue;
        };
        let (a, b) = (on_board(a.at), on_board(b.at));
        let mut path = vec![a, [a[0], a[1], JUMPER_RISE_MM]];
        path.extend(jumper.bends.iter().map(|bend| {
            [
                bend[0] as f64 / 1e6,
                -(bend[1] as f64) / 1e6,
                JUMPER_RISE_MM,
            ]
        }));
        path.push([b[0], b[1], JUMPER_RISE_MM]);
        path.push(b);
        out.jumpers.push((jumper.part.clone(), path, jumper.rgb));
        out.jumper_ends.push((jumper.part.clone(), ends));
    }
    out
}

/// The assembly of a session as it stands at `turn`.
pub(crate) fn assembly_of(project: &str, turn: u64, session: &Session) -> Result<Assembly, String> {
    let Some(layout) = super::protoboard::board_of(session)? else {
        return Err("This project has no protoboard yet.".to_owned());
    };
    let contacts = super::protoboard::contacts_of(session)?;
    let circuit = super::super::circuit::bound(project, turn, session);
    let document = match &*circuit {
        Ok(circuit) => circuit.projection.as_ref().ok().map(|p| &p.document),
        Err(_) => None,
    };
    Ok(assemble(&layout, &contacts, document))
}

/// Which camera looks at the assembly and how.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Camera {
    /// The flat overhead view: straight down, never orbited.
    pub(crate) overhead: bool,
    /// Turn about z, degrees: 0 looks from the board's bottom edge.
    pub(crate) yaw_deg: f64,
    /// Elevation above the board's plane, degrees: 90 looks straight down.
    pub(crate) pitch_deg: f64,
    /// Pixels per millimetre, the same everywhere in the picture.
    pub(crate) px_per_mm: f64,
    /// The point at the picture's centre.
    pub(crate) target: V3,
}

/// The zoom range, pixels per millimetre.
const ZOOM: (f64, f64) = (0.25, 200.0);

impl Camera {
    pub(crate) fn overhead() -> Camera {
        Camera {
            overhead: true,
            yaw_deg: 0.0,
            pitch_deg: 90.0,
            px_per_mm: 4.0,
            target: [0.0; 3],
        }
    }

    pub(crate) fn spatial() -> Camera {
        Camera {
            overhead: false,
            yaw_deg: 20.0,
            pitch_deg: 35.0,
            px_per_mm: 4.0,
            target: [0.0; 3],
        }
    }

    /// Screen right, screen up and the direction toward the eye.
    fn basis(&self) -> (V3, V3, V3) {
        let (sy, cy) = self.yaw_deg.to_radians().sin_cos();
        let (sp, cp) = self.pitch_deg.to_radians().sin_cos();
        let d = [sy * cp, -cy * cp, sp];
        let r = [cy, sy, 0.0];
        // u = d × r
        let u = [
            d[1] * r[2] - d[2] * r[1],
            d[2] * r[0] - d[0] * r[2],
            d[0] * r[1] - d[1] * r[0],
        ];
        (r, u, d)
    }

    /// Where `p` lands in the picture, pixels, and how near the eye it is (larger is nearer).
    pub(crate) fn project(&self, p: V3) -> (f64, f64, f64) {
        let (r, u, d) = self.basis();
        let rel = sub(p, self.target);
        (
            f64::from(VIEW_W) / 2.0 + dot(rel, r) * self.px_per_mm,
            f64::from(VIEW_H) / 2.0 - dot(rel, u) * self.px_per_mm,
            dot(rel, d),
        )
    }

    /// Turns the 3D view. The overhead view stays flat and says so.
    pub(crate) fn orbit(&mut self, yaw: f64, pitch: f64) -> Result<(), String> {
        if self.overhead {
            return Err(
                "The overhead view is flat; orbit turns the 3D view. Press 3D view first."
                    .to_owned(),
            );
        }
        self.yaw_deg = (self.yaw_deg + yaw).rem_euclid(360.0);
        self.pitch_deg = (self.pitch_deg + pitch).clamp(5.0, 90.0);
        Ok(())
    }

    /// Moves the view by screen pixels: right and up.
    pub(crate) fn pan(&mut self, right_px: f64, up_px: f64) {
        let (r, u, _) = self.basis();
        self.target = add(
            self.target,
            add(
                scale(r, right_px / self.px_per_mm),
                scale(u, up_px / self.px_per_mm),
            ),
        );
    }

    /// The board point under a pixel of the overhead view, as a layout position in nm: where a
    /// pointer bend lands before it is snapped to the pitch. `None` in the 3D view, whose pixels
    /// are not one plane.
    pub(crate) fn board_point(&self, x: f64, y: f64) -> Option<[i64; 2]> {
        if !self.overhead {
            return None;
        }
        let (r, u, _) = self.basis();
        let p = add(
            self.target,
            add(
                scale(r, (x - f64::from(VIEW_W) / 2.0) / self.px_per_mm),
                scale(u, (f64::from(VIEW_H) / 2.0 - y) / self.px_per_mm),
            ),
        );
        // The inverse of `on_board`: the layout's y runs down the board.
        Some([(p[0] * 1e6).round() as i64, (-p[1] * 1e6).round() as i64])
    }

    pub(crate) fn zoom(&mut self, factor: f64) {
        self.px_per_mm = (self.px_per_mm * factor).clamp(ZOOM.0, ZOOM.1);
    }

    /// Centres the box from `lo` to `hi` and fits it, with at least 5 mm around its centre.
    pub(crate) fn frame(&mut self, lo: V3, hi: V3) {
        self.target = scale(add(lo, hi), 0.5);
        let radius = (dot(sub(hi, lo), sub(hi, lo)).sqrt() / 2.0).max(5.0);
        self.px_per_mm = (0.4 * f64::from(VIEW_W.min(VIEW_H)) / radius).clamp(ZOOM.0, ZOOM.1);
    }
}

/// The corners of a box, for framing.
fn bounds(points: impl IntoIterator<Item = V3>) -> Option<(V3, V3)> {
    let mut lo = [f64::INFINITY; 3];
    let mut hi = [f64::NEG_INFINITY; 3];
    let mut any = false;
    for p in points {
        any = true;
        for k in 0..3 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
    }
    any.then_some((lo, hi))
}

/// The body that hides `hole` from `camera`, if one does.
pub(crate) fn hidden_by(a: &Assembly, camera: &Camera, hole: &str) -> Option<String> {
    let at = a.hole(hole)?;
    let (_, _, toward) = camera.basis();
    a.bodies
        .iter()
        .filter_map(|b| b.cuboid.entered_by(at, toward).map(|t| (t, &b.part)))
        .min_by(|x, y| x.0.total_cmp(&y.0))
        .map(|(_, part)| part.clone())
}

/// The hole nearest a point of the picture, within 8 pixels, that the camera can see (any hole,
/// seeing through bodies).
pub(crate) fn pick(a: &Assembly, camera: &Camera, at: [f64; 2], through: bool) -> Option<String> {
    a.holes
        .iter()
        .map(|(name, p)| {
            let (x, y, _) = camera.project(*p);
            ((x - at[0]).powi(2) + (y - at[1]).powi(2), name)
        })
        .filter(|(d2, name)| *d2 <= 64.0 && (through || hidden_by(a, camera, name).is_none()))
        .min_by(|x, y| x.0.total_cmp(&y.0))
        .map(|(_, name)| name.clone())
}

/// The part whose body a press of the picture lands on: the body that hides, from this camera, the
/// hole nearest the press within 8 pixels. `None` when that hole is in sight or there is none.
pub(crate) fn pick_body(a: &Assembly, camera: &Camera, at: [f64; 2]) -> Option<String> {
    let hole = pick(a, camera, at, true)?;
    hidden_by(a, camera, &hole)
}

/// How far from a hole's centre a press on the board's face still takes that hole, mm: half the
/// 2.54 mm pitch, so two holes never both answer.
const HOLE_REACH_MM: f64 = 1.27;

// One identity in every view (Workbench, "Share occurrence and contact IDs with `lince-scene`, the
// sheet and the 3D picker"). The bench views and the Assembly view both answer a press with these
// functions, and both draw the selection through [`selected_parts`] and [`Assembly::hole`], so a
// selection made in one is the selection the others show:
//
// - an occurrence is its binding occurrence key (`assembly/bindings`), the local placement key a
//   scene placement holds, named with its first port ([`occurrence_ref`]);
// - a contact is `ObjectKey::Contact { hole }`;
// - the sheet keeps `SheetPin`, which names a part not yet bound to an occurrence.

/// The occurrence `occurrence` as every view selects it: `ObjectKey::Port` of its first port, in
/// the bindings' (occurrence, port) order. `None` when no binding names it.
pub(crate) fn occurrence_ref(
    project: &ProjectId,
    bound: &Bindings,
    occurrence: &str,
) -> Option<Result<ObjectRef, String>> {
    let first = bound.records().find(|b| b.occurrence == occurrence)?;
    Some(identity(
        project,
        Discipline::Assembly,
        ObjectKey::Port {
            occurrence: occurrence.to_owned(),
            port: first.port.clone(),
        },
    ))
}

fn identity(
    project: &ProjectId,
    discipline: Discipline,
    key: ObjectKey,
) -> Result<ObjectRef, String> {
    ObjectRef::new(project.clone(), Vec::new(), discipline, key).map_err(|e| e.to_string())
}

/// The selection a press on `part`'s body makes, in the bench views and the Assembly view alike.
/// A part the sheet draws is its occurrence ([`occurrence_ref`]): the one its symbol's pins are
/// bound to, or, bound to none yet, the sheet pin of its first lead. A body the sheet does not
/// draw is a jumper or cable, `ObjectKey::Conductor` by the reference its rows use.
pub(crate) fn part_ref(
    session: &Session,
    project: &ProjectId,
    part: &str,
) -> Result<ObjectRef, String> {
    let parts = sheet_parts(session)?;
    let Some(drawn) = parts.iter().find(|p| p.reference == part) else {
        return identity(
            project,
            Discipline::Bench,
            ObjectKey::Conductor {
                part: part.to_owned(),
            },
        );
    };
    let bound = crate::driver::experiment::view::live::bindings_of(session)?;
    let owners: BTreeSet<&str> = bound
        .records()
        .filter(|b| b.belongs_to(drawn) && !b.signal(session.scene()))
        .map(|b| b.occurrence.as_str())
        .collect();
    let owner = match owners.len() {
        0 => None,
        1 => owners.first().copied(),
        n => {
            return Err(format!(
                "{part}'s sheet pins are bound to {n} occurrences ({}): one part is one \
                 occurrence, so nothing was selected",
                owners.iter().copied().collect::<Vec<_>>().join(", ")
            ));
        }
    };
    if let Some(owner) = owner {
        return occurrence_ref(project, &bound, owner)
            .unwrap_or_else(|| Err(format!("occurrence {owner} has no port")));
    }
    let (_, package) = super::seat::drawn_part(session, part)?;
    let pin = super::seat::leads_of(&package)?[0].1.pin.clone();
    let id = drawn
        .pins
        .get(&pin)
        .ok_or_else(|| format!("{part} pin {pin} is in no unit the sheet draws"))?;
    identity(
        project,
        Discipline::Electronics,
        ObjectKey::SheetPin {
            sheet_path: id.path.clone(),
            symbol: id.symbol.clone(),
            pin,
        },
    )
}

/// The selection a press on the board's face makes, at `local` (mm, in the board block's own
/// frame from its centre, as the Assembly view's pick gives it): the contact of the hole there,
/// within half a pitch. `None` between holes.
pub(crate) fn board_hole(a: &Assembly, local: V3) -> Option<String> {
    let slab = a.slab.as_ref()?;
    let axes = slab.cuboid.axes();
    let at = (0..3).fold(slab.cuboid.center, |p, k| add(p, scale(axes[k], local[k])));
    a.holes
        .iter()
        .map(|(name, p)| {
            (
                ((p[0] - at[0]).powi(2) + (p[1] - at[1]).powi(2)).sqrt(),
                name,
            )
        })
        .filter(|(d, _)| *d <= HOLE_REACH_MM)
        .min_by(|x, y| x.0.total_cmp(&y.0))
        .map(|(_, name)| name.clone())
}

/// Where `hole` stands in the board block's own frame from its centre, mm: the inverse of
/// [`board_hole`], for a view that draws the board as a block to mark it.
pub(crate) fn board_local(a: &Assembly, hole: &str) -> Option<V3> {
    let slab = a.slab.as_ref()?;
    let d = sub(a.hole(hole)?, slab.cuboid.center);
    let axes = slab.cuboid.axes();
    Some([dot(d, axes[0]), dot(d, axes[1]), dot(d, axes[2])])
}

/// The bodies a selection names as an occurrence, by part reference: every part bound to the
/// selected occurrence port's occurrence, the part a sheet pin is drawn in, a selected conductor.
/// Empty for any other selection, and where the sources do not read.
pub(crate) fn selected_parts(session: &Session, selected: &ObjectKey) -> BTreeSet<String> {
    let symbols: BTreeSet<(String, String)> = match selected {
        ObjectKey::Conductor { part } => return BTreeSet::from([part.clone()]),
        ObjectKey::SheetPin { sheet_path, symbol, pin } => {
            let Ok(sheet) = ProjectSheet::read(&kicad_files(session)) else {
                return BTreeSet::new();
            };
            return sheet.placed_pin(&lince_ecad::kicad::sheet::PinId {
                path: sheet_path.clone(), symbol: symbol.clone(), number: pin.clone(),
            }).and_then(|id| sheet.reference(id)).into_iter().collect();
        }
        ObjectKey::Port { occurrence, .. } => {
            let Ok(bound) = crate::driver::experiment::view::live::bindings_of(session) else {
                return BTreeSet::new();
            };
            bound
                .records()
                .filter(|b| b.occurrence == *occurrence)
                .filter_map(|b| Some((b.sheet_path.clone()?, b.symbol_uuid.clone()?)))
                .collect()
        }
        _ => return BTreeSet::new(),
    };
    let Ok(parts) = sheet_parts(session) else {
        return BTreeSet::new();
    };
    parts
        .into_iter()
        .filter(|p| p.pins.values().any(|id| symbols.contains(&(id.path.clone(), id.symbol.clone()))))
        .map(|p| p.reference)
        .collect()
}

/// The selection a pick in the Assembly view makes, the same one a press in the bench views
/// makes: on the bench envelope a body is its part ([`part_ref`]) and the board's face the
/// contact of the hole there ([`board_hole`]); any other occurrence is the occurrence its scene
/// placement's key names in the bindings ([`occurrence_ref`]), else that placement. With it, how
/// to say it; `Ok(None)` on the board between holes.
pub(crate) fn picked_ref(
    session: &Session,
    project: &ProjectId,
    turn: u64,
    pick: &Pick,
) -> Result<Option<(ObjectRef, String)>, String> {
    if pick.design == BENCH {
        if pick.block_name == BOARD_BLOCK {
            let a = assembly_of(&project.0, turn, session)?;
            return Ok(board_hole(&a, pick.local_mm).map(|hole| {
                (
                    crate::driver::named_nets::graph::contact_ref(project, &hole),
                    format!("contact {hole}"),
                )
            }));
        }
        let object = part_ref(session, project, &pick.block_name)?;
        return Ok(Some((object, pick.block_name.clone())));
    }
    let key = session
        .scene()
        .placements
        .get(&pick.slot)
        .and_then(|p| p.key.clone());
    if let Some(key) = key {
        let bound = crate::driver::experiment::view::live::bindings_of(session)?;
        if let Some(found) = occurrence_ref(project, &bound, &key) {
            return found.map(|object| Some((object, format!("occurrence {key}"))));
        }
    }
    let object = identity(
        project,
        Discipline::Assembly,
        ObjectKey::Placement(pick.slot),
    )?;
    Ok(Some((object, format!("occurrence {}", pick.number))))
}

/// What the Assembly view marks for the session's selection, among the blocks it draws: the
/// blocks the selection names as an occurrence, by occurrence number and block, and where a
/// selected contact stands on each bench envelope. The inverse of [`picked_ref`], so a selection
/// made in any view is marked there.
pub(crate) fn assembly_marks(
    session: &Session,
    project: &ProjectId,
    turn: u64,
    selected: &ObjectKey,
    boxes: &[WorldBox],
) -> (Vec<(usize, usize)>, Vec<V3>) {
    if let ObjectKey::Contact { hole } = selected {
        let Some(local) = assembly_of(&project.0, turn, session)
            .ok()
            .and_then(|a| board_local(&a, hole))
        else {
            return (Vec::new(), Vec::new());
        };
        let spots = boxes
            .iter()
            .filter(|b| b.design == BENCH && b.name == BOARD_BLOCK)
            .map(|b| (0..3).fold(b.centre, |p, k| add(p, scale(b.axes[k], local[k]))))
            .collect();
        return (Vec::new(), spots);
    }
    let parts = selected_parts(session, selected);
    let keyed = |slot: &lince_scene::ids::SlotId| {
        session
            .scene()
            .placements
            .get(slot)
            .and_then(|p| p.key.as_deref().map(str::to_owned))
    };
    let blocks = boxes
        .iter()
        .filter(|b| {
            (b.design == BENCH && b.name != BOARD_BLOCK && parts.contains(&b.name))
                || match selected {
                    ObjectKey::Placement(slot) => b.slot == *slot,
                    ObjectKey::Port { occurrence, .. } => {
                        keyed(&b.slot).as_deref() == Some(occurrence.as_str())
                    }
                    _ => false,
                }
        })
        .map(|b| (b.number, b.block))
        .collect();
    (blocks, Vec::new())
}

/// The block the Assembly view's bench envelope draws the board as (`assembly::model`, its bench
/// design).
const BOARD_BLOCK: &str = "board";

/// Every part the project's sheet draws.
fn sheet_parts(session: &Session) -> Result<Vec<SheetPart>, String> {
    ProjectSheet::read(&kicad_files(session))?.parts()
}

/// The length of the scale bar, mm: a round length between 40 and 160 pixels where one exists.
pub(crate) fn scale_bar(px_per_mm: f64) -> f64 {
    const ROUND: [f64; 10] = [0.5, 1.0, 2.0, 5.0, 10.0, 20.0, 50.0, 100.0, 200.0, 500.0];
    ROUND
        .iter()
        .copied()
        .find(|mm| (40.0..=160.0).contains(&(mm * px_per_mm)))
        .unwrap_or_else(|| {
            ROUND
                .iter()
                .copied()
                .min_by(|a, b| {
                    ((a * px_per_mm) - 100.0)
                        .abs()
                        .total_cmp(&((b * px_per_mm) - 100.0).abs())
                })
                .unwrap_or(10.0)
        })
}

/// The colours of the picture. Shapes carry the meaning; these only separate surfaces.
const BACKGROUND: [u8; 3] = [24, 27, 31];
const BOARD: [u8; 3] = [214, 214, 200];
const HOLE: [u8; 3] = [35, 35, 35];
const BODY: [u8; 3] = [70, 110, 160];
const LEAD: [u8; 3] = [170, 170, 170];
const EDGE: [u8; 3] = [15, 15, 15];
const SELECTED: [u8; 3] = [230, 70, 40];
/// Both ends of the selected wire, drawn over every body so a hidden end is still marked.
const WIRE_END: [u8; 3] = [250, 200, 40];
const BAR: [u8; 3] = [240, 240, 240];
/// How much of a body shows when the view sees through it.
const SEE_THROUGH_ALPHA: f64 = 0.3;

/// How a mark meets the depth buffer: whether something nearer hides it, and whether it hides
/// what is drawn after it.
#[derive(Clone, Copy)]
struct Pen {
    test: bool,
    write: bool,
}

/// A picture with a depth buffer: larger depth is nearer the eye.
struct Canvas {
    px: Vec<u8>,
    depth: Vec<f64>,
}

impl Canvas {
    fn new() -> Canvas {
        let n = (VIEW_W * VIEW_H) as usize;
        let mut px = Vec::with_capacity(n * 4);
        for _ in 0..n {
            px.extend_from_slice(&[BACKGROUND[0], BACKGROUND[1], BACKGROUND[2], 255]);
        }
        Canvas {
            px,
            depth: vec![f64::NEG_INFINITY; n],
        }
    }

    fn put(&mut self, [x, y]: [i64; 2], depth: f64, rgb: [u8; 3], alpha: f64, pen: Pen) {
        if x < 0 || y < 0 || x >= i64::from(VIEW_W) || y >= i64::from(VIEW_H) {
            return;
        }
        let i = (y as usize) * VIEW_W as usize + x as usize;
        if pen.test && depth < self.depth[i] - 1e-6 {
            return;
        }
        for k in 0..3 {
            let old = f64::from(self.px[4 * i + k]);
            self.px[4 * i + k] = (f64::from(rgb[k]) * alpha + old * (1.0 - alpha)).round() as u8;
        }
        if pen.write {
            self.depth[i] = depth;
        }
    }

    #[cfg(test)]
    fn pixel(&self, x: i64, y: i64) -> [u8; 3] {
        let i = 4 * ((y as usize) * VIEW_W as usize + x as usize);
        [self.px[i], self.px[i + 1], self.px[i + 2]]
    }

    fn triangle(&mut self, p: [(f64, f64, f64); 3], rgb: [u8; 3], alpha: f64, write: bool) {
        let area = (p[1].0 - p[0].0) * (p[2].1 - p[0].1) - (p[2].0 - p[0].0) * (p[1].1 - p[0].1);
        if area.abs() < 1e-9 {
            return;
        }
        let x0 = p
            .iter()
            .map(|q| q.0)
            .fold(f64::INFINITY, f64::min)
            .floor()
            .max(0.0) as i64;
        let x1 = p
            .iter()
            .map(|q| q.0)
            .fold(f64::NEG_INFINITY, f64::max)
            .ceil()
            .min(f64::from(VIEW_W)) as i64;
        let y0 = p
            .iter()
            .map(|q| q.1)
            .fold(f64::INFINITY, f64::min)
            .floor()
            .max(0.0) as i64;
        let y1 = p
            .iter()
            .map(|q| q.1)
            .fold(f64::NEG_INFINITY, f64::max)
            .ceil()
            .min(f64::from(VIEW_H)) as i64;
        for y in y0..y1 {
            for x in x0..x1 {
                let (cx, cy) = (x as f64 + 0.5, y as f64 + 0.5);
                let edge = |a: (f64, f64, f64), b: (f64, f64, f64)| {
                    ((b.0 - a.0) * (cy - a.1) - (cx - a.0) * (b.1 - a.1)) / area
                };
                let (w0, w1, w2) = (edge(p[1], p[2]), edge(p[2], p[0]), edge(p[0], p[1]));
                if w0 < 0.0 || w1 < 0.0 || w2 < 0.0 {
                    continue;
                }
                let depth = w0 * p[0].2 + w1 * p[1].2 + w2 * p[2].2;
                self.put([x, y], depth, rgb, alpha, Pen { test: true, write });
            }
        }
    }

    fn line(&mut self, a: (f64, f64, f64), b: (f64, f64, f64), rgb: [u8; 3], test: bool) {
        let steps = (b.0 - a.0).abs().max((b.1 - a.1).abs()).ceil().max(1.0) as i64;
        for i in 0..=steps {
            let t = i as f64 / steps as f64;
            let depth = a.2 + (b.2 - a.2) * t + 0.05;
            self.put(
                [
                    (a.0 + (b.0 - a.0) * t).floor() as i64,
                    (a.1 + (b.1 - a.1) * t).floor() as i64,
                ],
                depth,
                rgb,
                1.0,
                Pen { test, write: true },
            );
        }
    }

    fn dot(&mut self, c: (f64, f64, f64), r: i64, rgb: [u8; 3], test: bool) {
        let (x, y) = (c.0.floor() as i64, c.1.floor() as i64);
        for dy in -r..=r {
            for dx in -r..=r {
                self.put(
                    [x + dx, y + dy],
                    c.2 + 0.02,
                    rgb,
                    1.0,
                    Pen { test, write: true },
                );
            }
        }
    }

    fn ring(&mut self, c: (f64, f64, f64), r: i64, rgb: [u8; 3], test: bool) {
        let (x, y) = (c.0.floor() as i64, c.1.floor() as i64);
        for dy in -r - 1..=r + 1 {
            for dx in -r - 1..=r + 1 {
                let d2 = dx * dx + dy * dy;
                if d2 >= r * r && d2 <= (r + 1) * (r + 1) {
                    self.put(
                        [x + dx, y + dy],
                        c.2 + 0.05,
                        rgb,
                        1.0,
                        Pen { test, write: false },
                    );
                }
            }
        }
    }

    /// A shaded box: faces turned toward the eye, lit by how directly they face it.
    fn cuboid(&mut self, camera: &Camera, b: &Cuboid, rgb: [u8; 3], alpha: f64, write: bool) {
        let (_, _, toward) = camera.basis();
        let corners = b.corners();
        let axes = b.axes();
        let faces: [([usize; 4], V3); 6] = [
            ([0, 2, 6, 4], scale(axes[0], -1.0)),
            ([1, 3, 7, 5], axes[0]),
            ([0, 1, 5, 4], scale(axes[1], -1.0)),
            ([2, 3, 7, 6], axes[1]),
            ([0, 1, 3, 2], scale(axes[2], -1.0)),
            ([4, 5, 7, 6], axes[2]),
        ];
        for (quad, normal) in faces {
            let facing = dot(normal, toward);
            if facing <= 1e-9 {
                continue;
            }
            let k = 0.35 + 0.65 * facing;
            let shade = rgb.map(|c| (f64::from(c) * k).round().min(255.0) as u8);
            let q = quad.map(|i| camera.project(corners[i]));
            self.triangle([q[0], q[1], q[2]], shade, alpha, write);
            self.triangle([q[0], q[2], q[3]], shade, alpha, write);
        }
    }

    fn edges(&mut self, camera: &Camera, b: &Cuboid, test: bool) {
        let corners = b.corners();
        for i in 0..8usize {
            for bit in [1usize, 2, 4] {
                if i & bit == 0 {
                    self.line(
                        camera.project(corners[i]),
                        camera.project(corners[i | bit]),
                        EDGE,
                        test,
                    );
                }
            }
        }
    }
}

/// The assembly as `camera` sees it, as RGBA pixels. `selected` is the selected contact, `parts`
/// the bodies the selection names as an occurrence ([`selected_parts`]), drawn in the selection's
/// colour. `through` draws every body translucent, so a hole or lead behind one shows.
pub(crate) fn render(
    a: &Assembly,
    camera: &Camera,
    selected: Option<&str>,
    parts: &BTreeSet<String>,
    through: bool,
) -> Vec<u8> {
    let mut c = Canvas::new();
    paint(&mut c, a, camera, selected, parts, through);
    c.px
}

fn paint(
    c: &mut Canvas,
    a: &Assembly,
    camera: &Camera,
    selected: Option<&str>,
    parts: &BTreeSet<String>,
    through: bool,
) {
    let fill = |body: &Body| {
        if parts.contains(&body.part) {
            SELECTED
        } else {
            BODY
        }
    };
    if let Some(slab) = &a.slab {
        c.cuboid(camera, &slab.cuboid, BOARD, 1.0, true);
    }
    let r = ((0.35 * camera.px_per_mm).round() as i64).clamp(1, 3);
    for (_, p) in &a.holes {
        c.dot(camera.project([p[0], p[1], 0.01]), r, HOLE, true);
    }
    for (_, from, to) in &a.leads {
        c.line(camera.project(*from), camera.project(*to), LEAD, true);
    }
    for (_, path, rgb) in &a.jumpers {
        for pair in path.windows(2) {
            c.line(camera.project(pair[0]), camera.project(pair[1]), *rgb, true);
        }
    }
    if !through {
        for body in &a.bodies {
            c.cuboid(camera, &body.cuboid, fill(body), 1.0, true);
            c.edges(camera, &body.cuboid, true);
        }
    }
    if let Some(hole) = selected.and_then(|h| a.hole(h)) {
        c.ring(
            camera.project([hole[0], hole[1], 0.01]),
            r + 2,
            SELECTED,
            !through,
        );
    }
    // A selected wire end marks both of its ends, untested against depth: an end a body hides is
    // still marked, and `Wire ends` names which one is hidden.
    if let Some((_, ends)) = selected.and_then(|h| a.wire_of(h)) {
        for end in ends {
            if let Some(at) = a.hole(end) {
                c.ring(camera.project([at[0], at[1], 0.01]), r + 4, WIRE_END, false);
            }
        }
    }
    if through {
        for body in &a.bodies {
            c.cuboid(camera, &body.cuboid, fill(body), SEE_THROUGH_ALPHA, false);
            c.edges(camera, &body.cuboid, false);
        }
    }
    // The scale bar: a round length at the picture's own scale, with a tick at each end.
    let bar = scale_bar(camera.px_per_mm) * camera.px_per_mm;
    let y = f64::from(VIEW_H) - 12.0;
    c.line((10.0, y, 0.0), (10.0 + bar, y, 0.0), BAR, false);
    c.line((10.0, y - 4.0, 0.0), (10.0, y + 4.0, 0.0), BAR, false);
    c.line(
        (10.0 + bar, y - 4.0, 0.0),
        (10.0 + bar, y + 4.0, 0.0),
        BAR,
        false,
    );
}

/// What one view of one Castle keeps: both cameras, which is shown, and whether bodies are seen
/// through. Never the selection and never the circuit.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Views {
    pub(crate) spatial: bool,
    pub(crate) cameras: [Camera; 2],
    /// Whether each camera has been fitted to the board yet.
    pub(crate) framed: [bool; 2],
    pub(crate) through: bool,
}

impl Default for Views {
    fn default() -> Views {
        Views {
            spatial: false,
            cameras: [Camera::overhead(), Camera::spatial()],
            framed: [false; 2],
            through: false,
        }
    }
}

impl Views {
    fn index(&self) -> usize {
        usize::from(self.spatial)
    }

    pub(crate) fn camera(&self) -> &Camera {
        &self.cameras[self.index()]
    }

    pub(crate) fn camera_mut(&mut self) -> &mut Camera {
        let i = self.index();
        self.framed[i] = true;
        &mut self.cameras[i]
    }

    /// Fits each camera not yet fitted to the whole board.
    fn fit(&mut self, a: &Assembly) {
        let Some(slab) = &a.slab else {
            return;
        };
        let corners = slab.cuboid.corners();
        let Some((lo, hi)) = bounds(corners) else {
            return;
        };
        for i in 0..2 {
            if !self.framed[i] {
                self.cameras[i].frame([lo[0], lo[1], 0.0], [hi[0], hi[1], 0.0]);
                self.framed[i] = true;
            }
        }
    }
}

/// Frames the selected hole and, when a lead sits in it, the body of that part.
pub(crate) fn frame_selection(
    a: &Assembly,
    contacts: &[(String, String)],
    camera: &mut Camera,
    hole: &str,
) -> Result<String, String> {
    let at = a
        .hole(hole)
        .ok_or_else(|| format!("{hole} is not a hole of board {}", a.board))?;
    let mut points = vec![at];
    let mut said = format!("Framed {hole}");
    if let Some(body) = a.body_at(hole, contacts) {
        points.extend(body.cuboid.corners());
        said.push_str(&format!(" and {}, whose lead sits in it", body.part));
    }
    let (lo, hi) = bounds(points).unwrap_or((at, at));
    camera.frame(lo, hi);
    Ok(said)
}

/// The view's state in one line: which view, its camera, its scale and the selection.
pub(crate) fn status_text(a: &Assembly, views: &Views, selected: Option<&str>) -> String {
    let camera = views.camera();
    let which = if views.spatial {
        format!(
            "3D view · orbit yaw {:.0}°, pitch {:.0}°",
            camera.yaw_deg, camera.pitch_deg
        )
    } else {
        "Overhead view · looking straight down".to_owned()
    };
    let t = camera.target;
    let selection = match selected {
        None => "no contact selected".to_owned(),
        Some(hole) if a.hole(hole).is_none() => format!("selection {hole} is not on this board"),
        Some(hole) => match (hidden_by(a, camera, hole), views.through) {
            (Some(part), false) => {
                format!("selection {hole} is hidden behind {part} in this view: press See through")
            }
            (Some(part), true) => format!("selection {hole} seen through {part}"),
            (None, _) => format!("selection {hole} in sight"),
        },
    };
    format!(
        "{which} · {:.2} px per mm at physical scale, scale bar {} mm · centred on board ({:.2}, \
         {:.2}, {:.2}) mm · {selection} · see through {} · {} bodies, {} jumpers",
        camera.px_per_mm,
        scale_bar(camera.px_per_mm),
        t[0],
        -t[1] + 0.0,
        t[2],
        if views.through { "on" } else { "off" },
        a.bodies.len(),
        a.jumpers.len()
    )
}

/// Every dimension that no source states, by what it belongs to.
pub(crate) fn assumed_text(a: &Assembly) -> String {
    let mut out: Vec<String> = Vec::new();
    match &a.slab {
        Some(slab) => out.push(slab.assumed.clone()),
        None => out.push(format!("Board {} has no holes yet", a.board)),
    }
    for body in &a.bodies {
        let h = body.cuboid.half;
        out.push(format!(
            "{}: box {:.2} × {:.2} × {:.2} mm sized from {}; {}",
            body.part,
            2.0 * h[0],
            2.0 * h[1],
            2.0 * h[2],
            body.sized_from,
            body.assumed.join("; ")
        ));
    }
    if !a.jumpers.is_empty() {
        out.push(format!(
            "Jumpers run {JUMPER_RISE_MM} mm above the board, assumed; their bends are the layout's"
        ));
    }
    for missing in &a.unplaced {
        out.push(format!("Not drawn: {missing}"));
    }
    out.join("\n")
}

/// What the views can and cannot claim about fit.
pub(crate) fn fit_text(a: &Assembly) -> String {
    if a.bodies.is_empty() {
        return "Fit: not claimed. No part is placed yet, and the board's thickness is assumed."
            .to_owned();
    }
    format!(
        "Fit: not claimed. No detailed solid is linked to {}; each is a box sized from its package \
         or its lead holes, so a precise fit stays open.",
        a.bodies
            .iter()
            .map(|b| b.part.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    )
}

/// The contact table as `(part, socket)` pairs, for framing a part by one of its holes.
fn sockets(session: &Session) -> Vec<(String, String)> {
    super::protoboard::contacts_of(session)
        .map(|c| {
            c.rows()
                .iter()
                .map(|r| (r.part.clone(), r.socket.clone()))
                .collect()
        })
        .unwrap_or_default()
}

/// An opaque picture of the view's size, so the image has its natural size before it is drawn.
fn blank_png() -> Vec<u8> {
    use image::ImageEncoder;
    use image::codecs::png::{CompressionType, FilterType, PngEncoder};
    let pixels = vec![0u8; (VIEW_W * VIEW_H * 4) as usize];
    let mut out = Vec::new();
    let encoded =
        PngEncoder::new_with_quality(&mut out, CompressionType::Fast, FilterType::NoFilter)
            .write_image(&pixels, VIEW_W, VIEW_H, image::ExtendedColorType::Rgba8);
    if encoded.is_err() { Vec::new() } else { out }
}

/// An assembly under its project and session turn.
type Turned = ((String, u64), Rc<Result<Assembly, String>>);

/// The assembly at the session's turn, read once per turn for this view's picture and labels.
#[derive(Clone, Default)]
struct Built(Rc<RefCell<Option<Turned>>>);

impl Built {
    fn now(&self, shared: &Shared, turn: u64) -> Rc<Result<Assembly, String>> {
        let key = (shared.project.0.clone(), turn);
        if let Some((at, built)) = self.0.borrow().as_ref()
            && *at == key
        {
            return built.clone();
        }
        let built = Rc::new(assembly_of(
            &shared.project.0,
            turn,
            &shared.session.borrow(),
        ));
        *self.0.borrow_mut() = Some((key, built.clone()));
        built
    }
}

/// The two views, their controls and their labels.
pub(crate) fn controls(w: &mut World, section: NodeIdx, view: &Rc<Castle>) {
    let views: Rc<RefCell<Views>> = Rc::default();
    // Moves whenever a camera does, so the picture and the status follow.
    let tick: Signal<u64> = w.signal(0);
    let built = Built::default();
    let bump = move |w: &mut World| {
        let n = w.peek(tick).unwrap_or(0);
        w.set(tick, n.wrapping_add(1));
    };

    let row = look::wrap_row(w, section);
    let change = |w: &mut World,
                  row: NodeIdx,
                  label: &'static str,
                  act: fn(&mut Views) -> Result<String, String>| {
        let v = view.clone();
        let views = views.clone();
        look::button(w, row, label, move |w| {
            let said = act(&mut views.borrow_mut());
            bump(w);
            match said {
                Ok(said) | Err(said) => v.say(w, said),
            }
        });
    };
    change(w, row, "Overhead view", |s| {
        s.spatial = false;
        Ok("Overhead view. The selection and the circuit are unchanged.".to_owned())
    });
    change(w, row, "3D view", |s| {
        s.spatial = true;
        Ok("3D view. The selection and the circuit are unchanged.".to_owned())
    });
    change(w, row, "See through", |s| {
        s.through = !s.through;
        Ok(if s.through {
            "Seeing through every body: what is behind one shows.".to_owned()
        } else {
            "Bodies are solid again.".to_owned()
        })
    });
    let moves = look::wrap_row(w, section);
    change(w, moves, "Pan left", |s| {
        s.camera_mut().pan(-40.0, 0.0);
        Ok("Panned left 40 px.".to_owned())
    });
    change(w, moves, "Pan right", |s| {
        s.camera_mut().pan(40.0, 0.0);
        Ok("Panned right 40 px.".to_owned())
    });
    change(w, moves, "Pan up", |s| {
        s.camera_mut().pan(0.0, 40.0);
        Ok("Panned up 40 px.".to_owned())
    });
    change(w, moves, "Pan down", |s| {
        s.camera_mut().pan(0.0, -40.0);
        Ok("Panned down 40 px.".to_owned())
    });
    change(w, moves, "Zoom in", |s| {
        s.camera_mut().zoom(1.25);
        Ok(format!("Zoomed to {:.2} px per mm.", s.camera().px_per_mm))
    });
    change(w, moves, "Zoom out", |s| {
        s.camera_mut().zoom(0.8);
        Ok(format!("Zoomed to {:.2} px per mm.", s.camera().px_per_mm))
    });
    change(w, moves, "Orbit left", |s| {
        s.camera_mut()
            .orbit(-15.0, 0.0)
            .map(|()| "Orbited 15° left.".to_owned())
    });
    change(w, moves, "Orbit right", |s| {
        s.camera_mut()
            .orbit(15.0, 0.0)
            .map(|()| "Orbited 15° right.".to_owned())
    });
    change(w, moves, "Orbit up", |s| {
        s.camera_mut()
            .orbit(0.0, 15.0)
            .map(|()| "Orbited 15° up.".to_owned())
    });
    change(w, moves, "Orbit down", |s| {
        s.camera_mut()
            .orbit(0.0, -15.0)
            .map(|()| "Orbited 15° down.".to_owned())
    });
    {
        let v = view.clone();
        let views = views.clone();
        let built = built.clone();
        look::button(w, row, "Frame selection", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let Some(hole) = super::selected_contact(&shared) else {
                return v.say(
                    w,
                    "Select a contact first: press a hole in the Protoboard view or point at it \
                     in this one.",
                );
            };
            let turn = w.get(shared.turn);
            let now = built.now(&shared, turn);
            let said = match &*now {
                Ok(a) => {
                    let pairs = sockets(&shared.session.borrow());
                    let mut s = views.borrow_mut();
                    frame_selection(a, &pairs, s.camera_mut(), &hole)
                }
                Err(why) => Err(why.clone()),
            };
            bump(w);
            match said {
                Ok(said) | Err(said) => v.say(w, said),
            }
        });
    }
    {
        let v = view.clone();
        let views = views.clone();
        look::button(w, row, "Frame board", move |w| {
            let mut s = views.borrow_mut();
            let i = s.index();
            s.framed[i] = false;
            drop(s);
            bump(w);
            v.say(w, "Framed the whole board.");
        });
    }

    let key = w.image_from_bytes(Arc::<[u8]>::from(blank_png()));
    let picture = w.image(
        section,
        LayoutStyle::default().fixed(VIEW_W as f32, VIEW_H as f32),
        Visual::NONE,
        key,
        ImageFit::Fill,
    );
    w.semantics(
        picture,
        Semantics {
            role: Role::Image,
            name: Some("Bench view".into()),
            ..Default::default()
        },
    );
    // A drag orbits the 3D view and pans the overhead one; a press that does not move picks the
    // hole under it as the session's selection; the wheel zooms. Every one has a button above.
    {
        let v = view.clone();
        let zoomed = views.clone();
        let views = views.clone();
        let built = built.clone();
        let start: Rc<RefCell<Option<([f32; 2], Camera, bool)>>> = Rc::default();
        let dragged: ValueHandler = Rc::new(
            move |w: &mut World, _: NodeIdx, at: [f32; 2], phase: lince_wire::ValuePhase| {
                use lince_wire::ValuePhase;
                match phase {
                    ValuePhase::Begin => {
                        *start.borrow_mut() = Some((at, *views.borrow().camera(), false));
                    }
                    ValuePhase::Move => {
                        let Some((from, camera, _)) = *start.borrow() else {
                            return;
                        };
                        let (dx, dy) = (
                            f64::from(at[0] - from[0]) * f64::from(VIEW_W),
                            f64::from(at[1] - from[1]) * f64::from(VIEW_H),
                        );
                        let mut moved = camera;
                        if camera.overhead {
                            moved.pan(-dx, dy);
                        } else {
                            let _ = moved.orbit(-dx * 0.5, dy * 0.3);
                        }
                        *views.borrow_mut().camera_mut() = moved;
                        if let Some(s) = start.borrow_mut().as_mut() {
                            s.2 |= dx.abs() > 2.0 || dy.abs() > 2.0;
                        }
                        bump(w);
                    }
                    ValuePhase::End => {
                        let Some((from, _, moved)) = start.borrow_mut().take() else {
                            return;
                        };
                        if moved {
                            return;
                        }
                        let Some(shared) = v.shared(w) else {
                            return;
                        };
                        let turn = w.get(shared.turn);
                        let now = built.now(&shared, turn);
                        let Ok(a) = &*now else {
                            return;
                        };
                        let (camera, through) = {
                            let s = views.borrow();
                            (*s.camera(), s.through)
                        };
                        let point = [
                            f64::from(from[0]) * f64::from(VIEW_W),
                            f64::from(from[1]) * f64::from(VIEW_H),
                        ];
                        // Where the press fell on the board, for a wire's next bend: snapped to
                        // the pitch when the bend is added, never picked by screen distance.
                        shared
                            .work
                            .pointer_nm
                            .set(camera.board_point(point[0], point[1]));
                        // A press on a body selects its occurrence; seeing through, the holes
                        // under it answer instead.
                        if !through && let Some(part) = pick_body(a, &camera, point) {
                            let chosen = part_ref(&shared.session.borrow(), &shared.project, &part);
                            match chosen {
                                Ok(object) => {
                                    shared.select(w, Some(object));
                                    v.say(w, format!("Selected {part} by its body."));
                                }
                                Err(why) => v.say(w, format!("{part}'s body: {why}")),
                            }
                            return;
                        }
                        match pick(a, &camera, point, through) {
                            Some(hole) => {
                                shared.select(
                                    w,
                                    Some(crate::driver::named_nets::graph::contact_ref(
                                        &shared.project,
                                        &hole,
                                    )),
                                );
                                v.say(w, format!("Selected contact {hole}."));
                            }
                            None => v.say(w, "No visible hole under the pointer."),
                        }
                    }
                }
            },
        );
        let wheel: WheelHandler = Rc::new(move |w: &mut World, _: NodeIdx, steps: [f32; 2]| {
            zoomed
                .borrow_mut()
                .camera_mut()
                .zoom(0.8f64.powf(f64::from(steps[1])));
            bump(w);
        });
        let h = w.rows.handlers.entry(picture).or_default();
        h.value = Some((
            ValueSpec {
                axes: [true, true],
                ..Default::default()
            },
            dragged,
        ));
        h.wheel = Some(wheel);
        w.hit_dirty.insert(w.rows.item[picture as usize]);
    }
    {
        let v = view.clone();
        let views = views.clone();
        let built = built.clone();
        w.effect(move |w| {
            let _ = w.get(tick);
            let drawn = match v.shared(w) {
                Some(shared) => {
                    let turn = w.get(shared.turn);
                    let now = built.now(&shared, turn);
                    match &*now {
                        Ok(a) => {
                            let mut s = views.borrow_mut();
                            s.fit(a);
                            let parts = shared
                                .selected()
                                .map(|object| selected_parts(&shared.session.borrow(), &object.key))
                                .unwrap_or_default();
                            render(
                                a,
                                s.camera(),
                                super::selected_contact(&shared).as_deref(),
                                &parts,
                                s.through,
                            )
                        }
                        Err(_) => Canvas::new().px,
                    }
                }
                None => Canvas::new().px,
            };
            w.set_image_pixels(key, [VIEW_W, VIEW_H], drawn.into());
        });
    }
    let line = |w: &mut World, name: &str, text: fn(&Assembly, &Views, Option<&str>) -> String| {
        let v = view.clone();
        let views = views.clone();
        let built = built.clone();
        value(w, section, name, move |w| {
            let _ = w.get(tick);
            let Some(shared) = v.shared(w) else {
                return Arc::from("No project opened.");
            };
            let turn = w.get(shared.turn);
            let now = built.now(&shared, turn);
            Arc::from(match &*now {
                Ok(a) => {
                    let mut s = views.borrow_mut();
                    s.fit(a);
                    text(a, &s, super::selected_contact(&shared).as_deref())
                }
                Err(why) => why.clone(),
            })
        });
    };
    line(w, "Bench view status", status_text);
    line(w, "Assumed dimensions", |a, _, _| assumed_text(a));
    line(w, "Fit", |a, _, _| fit_text(a));
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_ailuros_package::Limits;
    use lince_ailuros_package::read::Archive;
    use lince_ailuros_project::session::Edit;

    /// The divider the plan publishes, opened as a builder opens it.
    const ARCHIVE: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../institute/trails/ailuros/examples/Divider.ailuros"
    );

    fn near(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    /// The published divider with the offered board laid under its contact table, as `Use offered
    /// board` lays it.
    fn divider() -> (Session, Assembly) {
        let mut archive = Archive::open_path(std::path::Path::new(ARCHIVE)).expect("opens");
        let mut session = Session::open(&mut archive, Limits::DEFAULT)
            .expect("the archive opens as a project")
            .0;
        let (_, bytes) =
            super::super::protoboard::propose(&session, &super::super::protoboard::Change::Offered)
                .expect("the offered board goes under the example's contact table");
        let preview = session
            .preview(&Edit::Source {
                path: "bench/layout.json".to_owned(),
                bytes,
            })
            .expect("it previews");
        session.apply(preview).expect("it applies");
        let a = assembly_of("divider", 1, &session).expect("the assembly");
        (session, a)
    }

    fn body<'a>(a: &'a Assembly, part: &str) -> &'a Body {
        a.bodies.iter().find(|b| b.part == part).expect("a body")
    }

    /// Bodies sized from the package, by hand from the example's own footprints: R_Test has two
    /// 1.2 mm pads 2.54 mm apart, 1.2 × 3.74 mm; J1_Test three 1.8 mm pads 2.54 mm apart,
    /// 1.8 × 6.88 mm. On the offered board B1 is at (0, 10.16) mm and B6 at (12.7, 10.16) mm, so
    /// R1 lies along the row at x = 6.35 mm. W1, which the sheet does not carry, spans C2 to C6,
    /// 10.16 mm, plus one pitch.
    #[test]
    fn bodies_are_sized_from_the_package_and_every_assumption_is_labelled() {
        let (_, a) = divider();
        let r1 = body(&a, "R1");
        assert!(near(2.0 * r1.cuboid.half[0], 3.74) && near(2.0 * r1.cuboid.half[1], 1.2));
        assert!(near(2.0 * r1.cuboid.half[2], BODY_HEIGHT_MM));
        assert!(near(r1.cuboid.center[0], 6.35) && near(r1.cuboid.center[1], -10.16));
        assert!(near(
            r1.cuboid.center[2],
            STANDOFF_MM + BODY_HEIGHT_MM / 2.0
        ));
        assert!(near(r1.cuboid.yaw, 0.0));
        assert!(r1.sized_from.contains("R_Test"), "{}", r1.sized_from);

        let j1 = body(&a, "J1");
        assert!(near(2.0 * j1.cuboid.half[0], 6.88) && near(2.0 * j1.cuboid.half[1], 1.8));
        assert!(near(j1.cuboid.center[0], 2.54) && near(j1.cuboid.center[1], -7.62));

        let w1 = body(&a, "W1");
        assert!(near(2.0 * w1.cuboid.half[0], 12.7), "{:?}", w1.cuboid);
        assert!(w1.sized_from.contains("lead holes"));

        let slab = a.slab.as_ref().expect("a board");
        assert!(near(2.0 * slab.cuboid.half[0], 73.66 + 2.0 * 2.54));
        assert!(near(2.0 * slab.cuboid.half[2], BREADBOARD_MM));

        let assumed = assumed_text(&a);
        assert!(assumed.contains("thickness 8.5 mm assumed"), "{assumed}");
        assert!(assumed.contains("R1: box 3.74 × 1.20 × 2.50 mm sized from the pad extent"));
        assert!(assumed.contains("height 2.5 mm assumed"));
        assert!(fit_text(&a).starts_with("Fit: not claimed. No detailed solid is linked to"));
    }

    /// Straight down, B3 (5.08, 10.16) mm lies under R1, which spans x 4.48–8.22 mm; B1 at x = 0
    /// does not, and A2 lies under J1.
    ///
    /// From the 3D view's default yaw 20°, pitch 35° the eye is toward (0.280, −0.770, 0.574). The
    /// ray from B3 rises to R1's 1 mm underside only after 1.34 mm across the row, past R1's 0.6
    /// mm half width, so R1 no longer hides it; but at t = 1.98 it reaches (5.63, −11.68, 1.14) mm
    /// and enters W1 (C2–C6, x 1.27–13.97 mm) and W2 (C3–C7, x 3.81–16.51 mm) at once: both span y
    /// −13.72 to −11.68 mm and z 1 to 3.5 mm. Either jumper stands in front of it. F30, at row 30,
    /// has nothing in front of it from either camera.
    /// One identity in every view (Workbench line 40). J1 of the divider is the occurrence
    /// `head-test` of its bindings, whose one port is `sense`. A press on J1's body in the bench's
    /// overhead view (over A2, which J1 hides) and a pick of J1's block in the Assembly view give
    /// the same `ObjectRef`, and contact A1 pressed in the bench view and picked on the board's
    /// face in the Assembly view (from below, where no body stands between) gives the same
    /// Contact key. Each view then marks what the other selected.
    #[test]
    fn a_body_press_and_an_assembly_pick_select_the_same_occurrence_and_contact() {
        use crate::driver::ailuros_project::assembly::model::{self, Member, PickMode};
        use lince_scene::doc::Pose;
        use lince_scene::ids::SlotId;
        use std::collections::BTreeMap;

        let (session, a) = divider();
        let project = ProjectId("divider".to_owned());

        // The bench view.
        let mut views = Views::default();
        views.fit(&a);
        let camera = *views.camera();
        let screen = |hole: &str| {
            let (x, y, _) = camera.project(a.hole(hole).expect("a hole of the board"));
            [x, y]
        };
        let pressed = pick_body(&a, &camera, screen("A2")).expect("J1's body is over A2");
        assert_eq!(pressed, "J1");
        let by_body = part_ref(&session, &project, &pressed).expect("J1 is one occurrence");
        assert_eq!(
            by_body.key,
            ObjectKey::Port {
                occurrence: "head-test".to_owned(),
                port: "sense".to_owned(),
            }
        );
        let hole = pick(&a, &camera, screen("A1"), true).expect("A1 under the press");
        let by_hole = crate::driver::named_nets::graph::contact_ref(&project, &hole);

        // The Assembly view: one occurrence of the bench envelope, unmoved.
        let slot = SlotId::generate();
        let design = model::design("divider", 1, &session, model::BENCH).expect("the envelope");
        let boxes = model::world_boxes(
            &[Member {
                number: 1,
                slot,
                design: model::BENCH.to_owned(),
            }],
            &BTreeMap::from([(slot, Pose::IDENTITY)]),
            &BTreeMap::from([(model::BENCH.to_owned(), design)]),
        );
        let j1 = body(&a, "J1").cuboid.center;
        let picked = model::pick(
            &boxes,
            [j1[0], j1[1], 100.0],
            [0.0, 0.0, -1.0],
            PickMode::Face,
        )
        .expect("J1's block is under the ray");
        assert_eq!(picked.block_name, "J1");
        let (by_pick, what) = picked_ref(&session, &project, 1, &picked)
            .expect("it resolves")
            .expect("a body always selects");
        assert_eq!(what, "J1");
        assert_eq!(
            by_pick, by_body,
            "the bench and the Assembly view select one occurrence"
        );

        let a1 = a.hole("A1").expect("A1");
        let under = model::pick(
            &boxes,
            [a1[0], a1[1], -100.0],
            [0.0, 0.0, 1.0],
            PickMode::Face,
        )
        .expect("the board's underside is over the ray");
        assert_eq!(under.block_name, BOARD_BLOCK);
        let (contact, said) = picked_ref(&session, &project, 1, &under)
            .expect("it resolves")
            .expect("a hole is under the pick");
        assert_eq!(said, "contact A1");
        assert_eq!(contact, by_hole, "one contact identity in both views");
        assert_eq!(
            contact.key,
            ObjectKey::Contact {
                hole: "A1".to_owned()
            }
        );

        // Each view marks the other's selection: J1's body in the bench, J1's block and A1's spot
        // in the Assembly view.
        assert_eq!(
            selected_parts(&session, &by_pick.key),
            BTreeSet::from(["J1".to_owned()])
        );
        let (blocks, _) = assembly_marks(&session, &project, 1, &by_body.key, &boxes);
        assert_eq!(blocks, vec![(1, picked.block)]);
        let (_, spots) = assembly_marks(&session, &project, 1, &by_hole.key, &boxes);
        assert_eq!(spots.len(), 1);
        assert!(
            near(spots[0][0], a1[0]) && near(spots[0][1], a1[1]),
            "{spots:?}"
        );
    }

    #[test]
    fn an_obstructing_body_hides_a_hole_and_see_through_shows_it() {
        let (_, a) = divider();
        let mut views = Views::default();
        views.fit(&a);
        assert_eq!(hidden_by(&a, views.camera(), "B3").as_deref(), Some("R1"));
        assert_eq!(hidden_by(&a, views.camera(), "B1"), None);
        assert_eq!(hidden_by(&a, views.camera(), "A2").as_deref(), Some("J1"));
        assert!(status_text(&a, &views, Some("B3")).contains("selection B3 is hidden behind R1"));

        // The pixel at B3 is R1's top in a solid view and mostly the hole through a see-through
        // one.
        let (x, y, _) = views.camera().project([5.08, -10.16, 0.01]);
        let (x, y) = (x.floor() as i64, y.floor() as i64);
        let pixel = |through: bool| {
            let mut c = Canvas::new();
            paint(&mut c, &a, views.camera(), None, &BTreeSet::new(), through);
            c.pixel(x, y)
        };
        let gap = |p: [u8; 3], q: [u8; 3]| {
            (0..3)
                .map(|k| (i32::from(p[k]) - i32::from(q[k])).abs())
                .sum::<i32>()
        };
        let (solid, through) = (pixel(false), pixel(true));
        assert!(
            gap(through, HOLE) < gap(solid, HOLE),
            "{solid:?} {through:?}"
        );
        views.through = true;
        assert!(status_text(&a, &views, Some("B3")).contains("selection B3 seen through R1"));
        assert_eq!(
            pick(&a, views.camera(), [x as f64 + 0.5, y as f64 + 0.5], true).as_deref(),
            Some("B3")
        );

        views.spatial = true;
        views.through = false;
        let front = hidden_by(&a, views.camera(), "B3");
        assert!(matches!(front.as_deref(), Some("W1" | "W2")), "{front:?}");
        assert_eq!(hidden_by(&a, views.camera(), "F30"), None);
        views.spatial = false;
        assert_eq!(hidden_by(&a, views.camera(), "F30"), None);
    }

    /// Physical scale and the camera moves, by hand: with the centre at the origin and 2 px per
    /// mm, the overhead view puts B3 (5.08, −10.16) mm at (240 + 10.16, 150 + 20.32) px.
    #[test]
    fn the_views_pan_zoom_orbit_and_frame_without_touching_the_selection() {
        let mut camera = Camera::overhead();
        camera.px_per_mm = 2.0;
        let (x, y, _) = camera.project([5.08, -10.16, 0.0]);
        assert!(near(x, 250.16) && near(y, 170.32), "{x} {y}");
        assert!(
            camera.orbit(15.0, 0.0).is_err(),
            "the overhead view stays flat"
        );
        camera.pan(40.0, 0.0);
        assert!(
            near(camera.target[0], 20.0),
            "40 px at 2 px per mm is 20 mm"
        );
        camera.zoom(1000.0);
        assert!(near(camera.px_per_mm, 200.0));
        assert_eq!(scale_bar(4.0), 10.0);

        let (session, a) = divider();
        let pairs = sockets(&session);
        let mut views = Views::default();
        views.fit(&a);
        let before = (
            session.generation(),
            session.bytes_of("bench/layout.json").map(<[u8]>::to_vec),
        );
        let said = frame_selection(&a, &pairs, views.camera_mut(), "B3").expect("B3 frames");
        assert_eq!(said, "Framed B3");
        assert!(near(views.camera().target[0], 5.08) && near(views.camera().target[1], -10.16));
        assert!(near(views.camera().px_per_mm, 0.4 * 300.0 / 5.0));
        let said = frame_selection(&a, &pairs, views.camera_mut(), "B1").expect("B1 frames");
        assert_eq!(said, "Framed B1 and R1, whose lead sits in it");

        let overhead = *views.camera();
        views.spatial = true;
        views
            .camera_mut()
            .orbit(15.0, 10.0)
            .expect("the 3D view orbits");
        assert!(near(views.camera().yaw_deg, 35.0) && near(views.camera().pitch_deg, 45.0));
        views.spatial = false;
        assert_eq!(
            *views.camera(),
            overhead,
            "the overhead camera kept its own frame"
        );
        let after = (
            session.generation(),
            session.bytes_of("bench/layout.json").map(<[u8]>::to_vec),
        );
        assert_eq!(before, after, "no camera change writes the circuit");
    }
}
