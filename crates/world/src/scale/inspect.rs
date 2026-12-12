//! One model inspected in an orthographic and a perspective view (stage 008; contract 03 tasks
//! 03.T03 and 03.T04, items D03.3 and D03.4, architecture M3.R5 and M3.R6).
//!
//! The model is a document's frame forest ([`DocFrames`]), built once: its frames and the
//! elements drawn for its occurrences are the one instance list both views read (D03.3). Each
//! view is a camera kept in a frame of the document and rooted there, so its render unit, GPU
//! cell and near plane come from that frame ([`RenderUnit::of`], D03.4): a view rooted at a
//! frame of nanometres draws a point one nanometre across at its true size, within a thousandth
//! of it. The views differ only in their origin and their projection — the scene's perspective
//! camera or the flat view's orthographic one ([`Projection`]) — so two views rooted at the same
//! frame draw the same entries bit for bit.
//!
//! **Selection** is by occurrence: a pick at a pixel of either view finds the drawn element
//! under it, through that view's own projection, and answers the placement it belongs to — a
//! durable `SlotId`, never a row — so the same occurrence is selected whichever view is picked,
//! and found again after a reopen.

use super::closeup::DRAWN_LIMIT;
use super::document::DocFrames;
use super::frame::{ElementKey, FrameId, Frames, Shape};
use super::view::{self, CameraPose, Lens, NOT_A_PATCH, Picture, Projection, Scratch};
use crate::math::DVec3;
use lince_scene::doc::{Document, POINT, Specimen};
use lince_scene::ids::SlotId;

/// A probe's ball, metres: half a nanometre across, so a pick finds it.
const PROBE_RADIUS_M: f64 = 2.5e-10;
/// How far from a drawn element's outline a pick still finds it, pixels.
pub const PICK_SLOP_PX: f32 = 2.0;

/// A view of a document: a camera kept in placement `frame`'s frame (position in its units,
/// direction and up in its axes), rooted there, and how it projects.
#[derive(Clone, Debug, PartialEq)]
pub struct ViewSpec {
    pub name: String,
    pub frame: SlotId,
    pub pos: DVec3,
    pub forward: DVec3,
    pub up: DVec3,
    pub projection: Projection,
}

impl ViewSpec {
    /// The view's lens: the default target with this view's projection.
    pub fn lens(&self) -> Lens {
        Lens {
            projection: self.projection,
            ..Lens::default()
        }
    }
}

/// One view's picture of the document.
#[derive(Clone, Debug)]
pub struct Shot {
    pub name: String,
    pub lens: Lens,
    /// The root frame's name.
    pub root: String,
    pub picture: Picture,
}

/// What both views show of a document.
#[derive(Clone, Debug)]
pub struct Inspection {
    pub frames: DocFrames,
    /// The element drawn for each occurrence.
    pub marks: Vec<(SlotId, ElementKey)>,
    pub shots: Vec<Shot>,
    /// The point fixture's element, when it is drawn at all.
    pub point: Option<ElementKey>,
}

/// The specimen's two views. The orthographic one looks straight down from 10 nm above the
/// specimen's plane, 20 nm from its centre to its top edge, with its far plane at 50 nm and near plane at half a root unit;
/// the perspective one looks from 50 nm above and 20 nm in front of the specimen at its middle.
/// Positions are given in nanometres and written in the specimen frame's unit, whatever it
/// declares; `nudge` (nm) moves both across their views (a render-origin shift).
pub fn specimen_views(doc: &Document, ids: &Specimen, nudge: DVec3) -> Vec<ViewSpec> {
    // Nanometres into the specimen frame's units.
    let k = 1e-9 / doc.unit_metres(ids.specimen);
    vec![
        ViewSpec {
            name: "Orthographic view".into(),
            frame: ids.specimen,
            pos: (DVec3::new(20.0, 17.5, 10.0) + nudge) * k,
            forward: DVec3::new(0.0, 0.0, -1.0),
            up: DVec3::new(0.0, 1.0, 0.0),
            projection: Projection::Orthographic {
                half_height: 20.0 * k,
                depth: 50.0 * k,
            },
        },
        ViewSpec {
            name: "Perspective view".into(),
            frame: ids.specimen,
            pos: (DVec3::new(20.0, -20.0, 50.0) + nudge) * k,
            forward: DVec3::new(0.0, 37.5, -50.0),
            up: DVec3::new(0.0, 0.0, 1.0),
            projection: Projection::Perspective,
        },
    ]
}

/// Draws a ball of `radius_m` metres at the origin of placement `slot`'s frame; its frame's
/// reach covers it, so the walk does not skip it.
fn mark(frames: &mut DocFrames, slot: SlotId, name: &str, radius_m: f64) -> Option<ElementKey> {
    let f = frames.frame(slot)?;
    let radius = radius_m / frames.frames.get(f).unit.metres;
    let key = frames
        .frames
        .add_element(f, name, DVec3::ZERO, Shape::Ball { radius });
    let reach = frames.frames.get(f).reach.max(2.0 * radius);
    frames.frames.set_reach(f, reach);
    Some(key)
}

/// A placement's name: its definition's.
fn name(doc: &Document, slot: SlotId) -> String {
    doc.placements
        .get(&slot)
        .and_then(|p| doc.definitions.get(&p.definition))
        .map(|d| d.name.to_string())
        .unwrap_or_default()
}

/// The specimen in `doc` seen by each of `views`.
pub fn inspect(doc: &Document, ids: &Specimen, views: &[ViewSpec]) -> Inspection {
    let mut frames = DocFrames::of(doc);
    let point = mark(
        &mut frames,
        ids.point,
        &name(doc, ids.point),
        POINT.to_f64() / 2.0,
    );
    let mut marks = Vec::with_capacity(3);
    if let Some(key) = point {
        marks.push((ids.point, key));
    }
    for probe in ids.probes {
        if let Some(key) = mark(&mut frames, probe, &name(doc, probe), PROBE_RADIUS_M) {
            marks.push((probe, key));
        }
    }
    let mut scratch = Scratch::default();
    let mut shots = Vec::with_capacity(views.len());
    for v in views {
        let Some(root) = frames.frame(v.frame) else {
            continue;
        };
        let pose = CameraPose {
            frame: root,
            pos: v.pos,
            forward: v.forward,
            up: v.up,
        };
        let lens = v.lens();
        let mut picture = Picture::new(root);
        view::draw(
            &frames.frames,
            &pose,
            root,
            lens,
            &mut scratch,
            &mut picture,
        );
        // A specimen is observed from outside. Clip the front of its slab at
        // the same physical plane as this camera's ray and depth buffer.
        if let Some(ortho) = &mut picture.ortho
            && ortho.depth[1] > picture.camera.near
        {
            ortho.depth[0] = picture.camera.near;
        }
        shots.push(Shot {
            name: v.name.clone(),
            lens,
            root: frames.frames.get(root).name.clone(),
            picture,
        });
    }
    Inspection {
        frames,
        marks,
        shots,
        point,
    }
}

fn apart(a: [f32; 2], b: [f32; 2]) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt()
}

/// The element drawn under pixel `at` (from the target's centre) of `pic`: of those whose drawn
/// outline holds it (within [`PICK_SLOP_PX`]), the one whose centre is nearest. Positions are
/// the GPU's — cells, single-precision offsets — through the view's own projection.
pub fn pick(frames: &Frames, pic: &Picture, lens: Lens, at: [f32; 2]) -> Option<ElementKey> {
    let mut best: Option<(f32, ElementKey)> = None;
    for d in pic
        .drawn
        .iter()
        .filter(|d| d.patch == NOT_A_PATCH && !d.far)
    {
        let Some((_, e)) = frames.element(d.element) else {
            continue;
        };
        let Some(centre) = pic.pixel(d, lens) else {
            continue;
        };
        let outline = e
            .probes()
            .iter()
            .filter_map(|p| pic.project(d.gpu_point(pic.view, p.as_vec3()), lens))
            .map(|q| apart(q, centre))
            .fold(0.0f32, f32::max);
        let off = apart(at, centre);
        if off <= outline + PICK_SLOP_PX && best.is_none_or(|(b, _)| off < b) {
            best = Some((off, d.element));
        }
    }
    best.map(|(_, key)| key)
}

impl Inspection {
    /// Intersect the balls at their submitted split-cell positions. With a
    /// forward component of one, ray t is camera depth in this root's units.
    pub fn pick_ray(&self, view: usize, at: [f32; 2]) -> Option<SlotId> {
        let pic = &self.shots.get(view)?.picture;
        let cam = &pic.camera;
        let [right, down, forward] = cam.view_rows();
        let [x, y] = at.map(|u| 2. * u - 1.);
        let (origin, ray, [near, far]) = if let Some(o) = &pic.ortho {
            (
                right * (x * o.half[0]) + down * (y * o.half[1]),
                forward,
                o.depth,
            )
        } else {
            (
                crate::math::Vec3::ZERO,
                forward + (right * (x * cam.aspect) + down * y) * (1. / cam.focal()),
                [cam.near, f32::INFINITY],
            )
        };
        let direction = ray.as_dvec3();
        let a = direction.length_squared();
        self.marks
            .iter()
            .filter_map(|&(slot, key)| {
                let d = pic.entry(key)?;
                let Shape::Ball { radius } = self.frames.frames.element(key)?.1.shape else {
                    return None;
                };
                let centre = d.gpu_point(pic.view, crate::math::Vec3::ZERO) - origin;
                let t = centre.as_dvec3().dot(direction) / a;
                let distance2 = (centre.as_dvec3() - direction * t).length_squared();
                let chord = (radius * d.scale as f64).powi(2) - distance2;
                if chord < 0. {
                    return None;
                }
                let dt = (chord / a).sqrt();
                let depth = [t - dt, t + dt]
                    .into_iter()
                    .find(|&z| z >= near as f64 && z <= far as f64)?;
                Some((depth, slot))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, slot)| slot)
    }

    /// The occurrence an element was drawn for.
    pub fn occurrence(&self, key: ElementKey) -> Option<SlotId> {
        self.marks
            .iter()
            .find(|(_, k)| *k == key)
            .map(|(slot, _)| *slot)
    }

    /// The element drawn for an occurrence.
    pub fn element(&self, slot: SlotId) -> Option<ElementKey> {
        self.marks
            .iter()
            .find(|(s, _)| *s == slot)
            .map(|(_, key)| *key)
    }

    /// Where view `view` draws occurrence `slot`'s centre, pixels from the target's centre.
    pub fn pixel_of(&self, view: usize, slot: SlotId) -> Option<[f32; 2]> {
        let shot = self.shots.get(view)?;
        let entry = shot.picture.entry(self.element(slot)?)?;
        shot.picture.pixel(entry, shot.lens)
    }

    /// The occurrence a pick at pixel `at` of view `view` selects.
    pub fn pick(&self, view: usize, at: [f32; 2]) -> Option<SlotId> {
        let shot = self.shots.get(view)?;
        self.occurrence(pick(&self.frames.frames, &shot.picture, shot.lens, at)?)
    }

    /// The point fixture's diameter as view `view` draws it, metres: its two poles along its
    /// frame's x as the GPU places them; `None` when the view does not draw it.
    pub fn point_drawn(&self, view: usize) -> Option<f64> {
        let shot = self.shots.get(view)?;
        let key = self.point?;
        let entry = shot.picture.entry(key).filter(|d| !d.far)?;
        let (_, e) = self.frames.frames.element(key)?;
        let probes = e.probes();
        let (a, b) = (probes.first()?, probes.get(1)?);
        let pa = entry.gpu_point(shot.picture.view, a.as_vec3()).as_dvec3();
        let pb = entry.gpu_point(shot.picture.view, b.as_vec3()).as_dvec3();
        Some((pa - pb).length() * shot.picture.unit.metres)
    }

    /// The worst error of the point fixture's poles as view `view` draws them, against their
    /// places through the nearest common ancestor, metres.
    pub fn point_error(&self, view: usize) -> Option<f64> {
        let shot = self.shots.get(view)?;
        let units = view::probe_error(&self.frames.frames, &shot.picture, self.point?)?;
        Some(units * shot.picture.unit.metres)
    }

    /// Whether view `view` draws the point fixture within [`DRAWN_LIMIT`] of its size.
    pub fn point_true_size(&self, view: usize) -> bool {
        let size = POINT.to_f64();
        match (self.point_drawn(view), self.point_error(view)) {
            (Some(drawn), Some(error)) => {
                (drawn - size).abs() <= size * DRAWN_LIMIT && error <= size * DRAWN_LIMIT
            }
            _ => false,
        }
    }

    /// The entries views `a` and `b` both draw, and whether each is the same in both bit for
    /// bit (cell, offset, rotation, scale): one instance list, two origins (D03.3).
    pub fn shared(&self, a: usize, b: usize) -> (usize, bool) {
        let (Some(x), Some(y)) = (self.shots.get(a), self.shots.get(b)) else {
            return (0, false);
        };
        let mut common = 0;
        let mut same = true;
        for d in &x.picture.drawn {
            let Some(e) = y
                .picture
                .drawn
                .iter()
                .find(|e| e.element == d.element && e.patch == d.patch)
            else {
                continue;
            };
            common += 1;
            same &= d.cell == e.cell
                && d.off.map(f32::to_bits) == e.off.map(f32::to_bits)
                && d.rot.map(f32::to_bits) == e.rot.map(f32::to_bits)
                && d.scale.to_bits() == e.scale.to_bits()
                && d.far == e.far;
        }
        (common, same)
    }

    /// The root frame of view `view`.
    pub fn root(&self, view: usize) -> Option<FrameId> {
        self.shots.get(view).map(|s| s.picture.root)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_scene::doc::{
        Coordinate, Decimal, DocOp, apply_all, display_unit, inverses, reexpress, specimen,
    };

    const ORTHO: usize = 0;
    const PERSPECTIVE: usize = 1;

    fn seen(doc: &Document, ids: &Specimen, nudge: DVec3) -> Inspection {
        inspect(doc, ids, &specimen_views(doc, ids, nudge))
    }

    fn check_true_size(i: &Inspection, unit_metres: f64) {
        for v in [ORTHO, PERSPECTIVE] {
            let pic = &i.shots[v].picture;
            assert_eq!(
                pic.unit.metres, unit_metres,
                "{}: render unit",
                i.shots[v].name
            );
            assert_eq!(pic.unit.near_metres(), 0.5 * unit_metres);
            assert_eq!(pic.unit.cell_metres(), 64.0 * unit_metres);
            let drawn = i.point_drawn(v).expect("the point fixture is drawn");
            assert!(
                (drawn - 1e-9).abs() <= 1e-12,
                "{}: drawn {drawn} m",
                i.shots[v].name
            );
            assert!(i.point_true_size(v), "{}", i.shots[v].name);
        }
        assert!(i.shots[ORTHO].picture.ortho.is_some());
        assert!(i.shots[PERSPECTIVE].picture.ortho.is_none());
    }

    /// Completion check of stage 008, drawing: a point fixture one nanometre across is drawn
    /// within a thousandth of its size by both views, each with the render unit, GPU cell and
    /// near plane of its root frame (the specimen's nanometre).
    #[test]
    fn both_views_draw_the_point_fixture_at_its_true_size() {
        let (doc, ids) = specimen();
        let i = seen(&doc, &ids, DVec3::ZERO);
        assert_eq!(i.shots.len(), 2);
        assert_eq!(i.shots[ORTHO].root, "Specimen");
        assert_eq!(i.shots[PERSPECTIVE].root, "Specimen");
        check_true_size(&i, 1e-9);
        // The orthographic view's scale does not fall with distance: 27 pixels a nanometre.
        let [a, b] = ids.probes.map(|p| i.pixel_of(ORTHO, p).expect("drawn"));
        assert!(
            ((a[1] - b[1]).abs() - 4.0 * 27.0).abs() < 0.01,
            "{a:?} {b:?}"
        );
    }

    /// D03.3: both views read one instance list — the same entries bit for bit — and each has
    /// its own origin; shifting the origins changes no entry.
    #[test]
    fn both_views_share_one_instance_list_with_their_own_origins() {
        let (doc, ids) = specimen();
        let i = seen(&doc, &ids, DVec3::ZERO);
        let (common, same) = i.shared(ORTHO, PERSPECTIVE);
        assert_eq!(common, 3, "the point fixture and both probes");
        assert!(same);
        assert_ne!(
            i.shots[ORTHO].picture.view,
            i.shots[PERSPECTIVE].picture.view
        );
        let shifted = seen(&doc, &ids, DVec3::new(1.5, -0.75, 3.0));
        for v in [ORTHO, PERSPECTIVE] {
            assert_eq!(i.shots[v].picture.drawn, shifted.shots[v].picture.drawn);
            assert_ne!(i.shots[v].picture.view, shifted.shots[v].picture.view);
        }
        check_true_size(&shifted, 1e-9);
    }

    /// Completion check of stage 008, selection: a pick where either view draws an occurrence
    /// selects that occurrence, the same in both views, after an origin shift too; a pick on
    /// empty space selects nothing.
    #[test]
    fn a_pick_in_either_view_selects_the_same_occurrence() {
        let (doc, ids) = specimen();
        for nudge in [DVec3::ZERO, DVec3::new(-2.0, 1.25, 0.5)] {
            let i = seen(&doc, &ids, nudge);
            for slot in ids.occurrences() {
                for v in [ORTHO, PERSPECTIVE] {
                    let at = i.pixel_of(v, slot).expect("drawn");
                    assert_eq!(i.pick(v, at), Some(slot), "view {v}");
                }
            }
            assert_eq!(i.pick(ORTHO, [-900.0, -500.0]), None);
            assert_eq!(i.pick(PERSPECTIVE, [-900.0, -500.0]), None);
        }
    }

    #[test]
    fn both_packed_cameras_use_the_root_near_plane() {
        let (doc, ids) = specimen();
        let i = seen(&doc, &ids, DVec3::ZERO);
        let near_metres = [ORTHO, PERSPECTIVE].map(|view| {
            let shot = &i.shots[view];
            let packed = crate::scale::render::Layer::default().snapshot(
                &shot.picture,
                &i.frames.frames,
                shot.lens,
                |_| false,
            );
            f64::from(packed.near) * packed.metres_per_unit
        });
        assert_eq!(near_metres, [0.5e-9; 2]);
    }

    #[test]
    fn exact_probe_positions_and_both_camera_layers_survive_undo_and_reopen() {
        use crate::scale::render::Layer;
        use lince_journal::model::{Edit, ModelStore};
        use lince_scene::doc::{DISPLAY_UNITS, PROBE_A, PROBE_B, convert, same_value};

        let (doc, ids) = specimen();
        let path = tempfile::tempdir().unwrap();
        let model = path.path().join("specimen");
        let mut store = ModelStore::create_dir(&model, doc).unwrap();
        let pm = display_unit("pm").unwrap();
        let ops = reexpress(store.document(), ids.specimen, pm).unwrap();
        let undo = inverses(&ops);
        let check = |doc: &Document, unit: f64| {
            let i = seen(doc, &ids, DVec3::ZERO);
            check_true_size(&i, unit);
            for (name, display) in DISPLAY_UNITS {
                let x = ids.probes.map(|slot| {
                    let coordinate = doc.placements[&slot].pose.coordinates()[0];
                    convert(coordinate.typed.unwrap(), doc.pose_unit(slot), display).unwrap()
                });
                assert!(!same_value(x[0], x[1]), "probe x collapsed in {name}");
                for (value, expected) in x.into_iter().zip([PROBE_A, PROBE_B]) {
                    let nm = convert(value, display, display_unit("nm").unwrap()).unwrap();
                    assert!(same_value(nm, expected), "{name} lost probe precision");
                }
            }
            for (view, shot) in i.shots.iter().enumerate() {
                let packed =
                    Layer::default()
                        .snapshot(&shot.picture, &i.frames.frames, shot.lens, |_| false);
                assert_eq!(packed.metres_per_unit, unit);
                assert_eq!(packed.instances.len(), 3);
                for slot in ids.occurrences() {
                    let pixel = i.pixel_of(view, slot).unwrap();
                    let at = std::array::from_fn(|k| 0.5 + pixel[k] / packed.size[k] as f32);
                    assert_eq!(i.pick_ray(view, at), Some(slot), "view {view}");
                }
                let point = i.point.unwrap();
                let sphere = packed
                    .instances
                    .iter()
                    .find(|p| (p.frame, p.index) == (point.frame.0, point.index))
                    .unwrap();
                let diameter = 2. * f64::from(sphere.model[0]) * unit;
                assert!((diameter - 1e-9).abs() <= 1e-12);
            }
        };
        check(store.document(), 1e-9);
        for (request, ops, unit) in [("change unit", ops, 1e-12), ("undo unit", undo, 1e-9)] {
            store
                .accept(&Edit {
                    request: request.into(),
                    actor: None,
                    ops,
                })
                .unwrap();
            check(store.document(), unit);
            drop(store);
            (store, _) = ModelStore::open_dir(&model).unwrap();
            check(store.document(), unit);
        }
    }

    /// Exact authored dimensions through a unit change, an edit and its undo: the specimen
    /// re-expressed in picometres draws with a picometre render unit, the point still one
    /// nanometre across; a typed sub-nanometre move of Probe B keeps both probes distinct and
    /// pickable; undoing both gives back the document and the drawing bit for bit.
    #[test]
    fn a_unit_change_and_an_edit_keep_the_drawing_and_the_selection() {
        let (mut doc, ids) = specimen();
        let before = seen(&doc, &ids, DVec3::ZERO);
        let original = doc.clone();
        let pm = display_unit("pm").expect("pm");
        let ops = reexpress(&doc, ids.specimen, pm).expect("exact");
        let undo_unit = apply_all(&mut doc, &ops).expect("applies");
        let after = seen(&doc, &ids, DVec3::ZERO);
        check_true_size(&after, 1e-12);
        for slot in ids.occurrences() {
            for v in [ORTHO, PERSPECTIVE] {
                let at = after.pixel_of(v, slot).expect("drawn");
                assert_eq!(after.pick(v, at), Some(slot));
                let was = before.pixel_of(v, slot).expect("drawn");
                assert!(apart(at, was) < 0.01, "view {v}: {at:?} against {was:?}");
            }
        }
        // Probe B moves by a typed 0.01 pm (10 fm): still distinct from Probe A.
        let from = doc.placements[&ids.probes[1]].pose;
        let [_, y, z] = from.coordinates();
        let x = Coordinate::typed(Decimal {
            mantissa: 40_003,
            scale: 2,
        });
        let edit = vec![DocOp::Move {
            slot: ids.probes[1],
            from,
            to: from.moved_to([x, y, z]),
        }];
        // The newest edit is undone first.
        let mut undo = apply_all(&mut doc, &edit).expect("moved");
        undo.extend(undo_unit);
        assert_eq!(undo.len(), 5);
        let moved = seen(&doc, &ids, DVec3::ZERO);
        for v in [ORTHO, PERSPECTIVE] {
            let at = moved.pixel_of(v, ids.probes[1]).expect("drawn");
            assert_eq!(moved.pick(v, at), Some(ids.probes[1]));
        }
        assert_eq!(undo, {
            let mut all = ops.clone();
            all.extend(edit.iter().cloned());
            inverses(&all)
        });
        apply_all(&mut doc, &undo).expect("undone");
        assert_eq!(doc, original);
        let again = seen(&doc, &ids, DVec3::ZERO);
        for v in [ORTHO, PERSPECTIVE] {
            assert_eq!(again.shots[v].picture.drawn, before.shots[v].picture.drawn);
            assert_eq!(
                again.shots[v].picture.digest(),
                before.shots[v].picture.digest()
            );
        }
    }
}
