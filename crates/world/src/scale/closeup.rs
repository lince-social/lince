//! Two distant close-ups of fixture B13 and the chain of sixteen nested frames (stage 007;
//! contract 03 task 03.T02, items D03.1 and D03.2, architecture M3.R4 to M3.R6).
//!
//! A **feature** is two marks — placements — in one frame, with the dimension authored for it
//! there. A **camera** is kept in a frame of the document, so it travels with that frame; its
//! view is rooted at that frame and takes its render unit from it (M3.R5). Each camera reads
//! every feature two ways:
//!
//! - **through the model**, between the marks' frames, in the feature's own frame: the same
//!   answer from every camera, whatever its frame, its render unit or its origin, and whatever
//!   moved above the feature's frame;
//! - **as drawn**, where the camera's view draws both marks: their centres as the GPU places
//!   them (cells, single-precision offsets) in the view's render unit, within a thousandth of
//!   the feature's size (M3.R5).
//!
//! The chain's step is measured through sixteen levels in the chain's first frame, against the
//! dimension authored for it and the stated budget; a seventeenth level (the document's root)
//! reports the limit instead of answering.

use super::document::{DocFrames, Measured};
use super::frame::{ElementKey, PathError, Shape};
use super::unit::RenderUnit;
use super::view::{self, CameraPose, Lens, Picture, Scratch};
use crate::math::{DVec3, Vec3};
use lince_scene::doc::{CHAIN_LEVELS, DistantCloseups, Document, GAP, GAUGE, NestedChain, STEP};
use lince_scene::ids::SlotId;

/// A mark's ball, as a fraction of its feature's dimension: big enough to cover pixels.
const MARK_RADIUS: f64 = 1.0 / 16.0;
/// A drawn feature is within this fraction of its size (M3.R5).
pub const DRAWN_LIMIT: f64 = 1e-3;

/// Two marks in one frame, and the dimension authored between them in that frame's units.
#[derive(Clone, Debug, PartialEq)]
pub struct Feature {
    pub name: String,
    pub frame: SlotId,
    pub marks: [SlotId; 2],
    pub authored: f64,
}

/// A camera kept in a placement's frame: position in that frame's units, view direction and up
/// in its axes.
#[derive(Clone, Debug, PartialEq)]
pub struct Camera {
    pub name: String,
    pub frame: SlotId,
    pub pos: DVec3,
    pub forward: DVec3,
    pub up: DVec3,
}

/// What one camera reads of one feature.
#[derive(Clone, Debug, PartialEq)]
pub struct Reading {
    pub camera: usize,
    pub feature: usize,
    /// Through the model, in the feature's own frame.
    pub local: Measured,
    /// As this camera's view draws it, metres; `None` when it does not draw both marks.
    pub drawn: Option<f64>,
}

/// One camera's view: its root, render unit and draw list.
#[derive(Clone, Debug)]
pub struct Shot {
    pub camera: usize,
    pub root: String,
    pub unit: RenderUnit,
    /// The draw list, bit for bit.
    pub digest: u64,
}

/// Everything the cameras read.
#[derive(Clone, Debug, Default)]
pub struct Readings {
    pub readings: Vec<Reading>,
    pub shots: Vec<Shot>,
}

impl Readings {
    /// The reading of `feature` by `camera`.
    pub fn get(&self, camera: usize, feature: usize) -> Option<&Reading> {
        self.readings
            .iter()
            .find(|r| r.camera == camera && r.feature == feature)
    }
}

/// The ball drawn for each mark of `features`, in the mark's own units, and its key.
fn mark_balls(
    frames: &mut DocFrames,
    features: &[Feature],
) -> Vec<Option<(ElementKey, ElementKey)>> {
    features
        .iter()
        .map(|f| {
            let feature = frames.frame(f.frame)?;
            let mut keys = [None, None];
            for (i, mark) in f.marks.iter().enumerate() {
                let m = frames.frame(*mark)?;
                // The feature's units into the mark's.
                let scale = frames.frames.rel(feature, m).ok()?.scale;
                let radius = f.authored * MARK_RADIUS * scale;
                keys[i] = Some(frames.frames.add_element(
                    m,
                    &format!("{} mark {}", f.name, i + 1),
                    DVec3::ZERO,
                    Shape::Ball { radius },
                ));
                let reach = frames.frames.get(m).reach.max(2.0 * radius);
                frames.frames.set_reach(m, reach);
            }
            Some((keys[0]?, keys[1]?))
        })
        .collect()
}

/// Where the GPU puts an element's centre, relative to the camera, in the view's render units.
fn drawn_centre(pic: &Picture, key: ElementKey) -> Option<DVec3> {
    let d = pic.entry(key).filter(|d| !d.far)?;
    Some(d.gpu_point(pic.view, Vec3::ZERO).as_dvec3())
}

/// Every camera's reading of every feature in `doc`.
pub fn read(doc: &Document, features: &[Feature], cameras: &[Camera]) -> Readings {
    let mut frames = DocFrames::of(doc);
    let balls = mark_balls(&mut frames, features);
    let mut out = Readings::default();
    let mut scratch = Scratch::default();
    for (ci, cam) in cameras.iter().enumerate() {
        let Some(root) = frames.frame(cam.frame) else {
            continue;
        };
        let pose = CameraPose {
            frame: root,
            pos: cam.pos,
            forward: cam.forward,
            up: cam.up,
        };
        let mut pic = Picture::new(root);
        view::draw(
            &frames.frames,
            &pose,
            root,
            Lens::default(),
            &mut scratch,
            &mut pic,
        );
        out.shots.push(Shot {
            camera: ci,
            root: frames.frames.get(root).name.clone(),
            unit: pic.unit,
            digest: pic.digest(),
        });
        for (fi, f) in features.iter().enumerate() {
            let (Some(within), Some(a), Some(b)) = (
                frames.frame(f.frame),
                frames.frame(f.marks[0]),
                frames.frame(f.marks[1]),
            ) else {
                continue;
            };
            let Ok(local) = frames.measure(a, b, within) else {
                continue;
            };
            let drawn = balls[fi].and_then(|(ka, kb)| {
                let (pa, pb) = (drawn_centre(&pic, ka)?, drawn_centre(&pic, kb)?);
                Some((pa - pb).length() * pic.unit.metres)
            });
            out.readings.push(Reading {
                camera: ci,
                feature: fi,
                local,
                drawn,
            });
        }
    }
    out
}

/// Fixture B13's two features: the gauge in Inspection A and the gap in Inspection B.
pub fn b13_features(ids: &DistantCloseups) -> Vec<Feature> {
    vec![
        Feature {
            name: "Gauge A".into(),
            frame: ids.a,
            marks: ids.gauge,
            authored: GAUGE.to_f64(),
        },
        Feature {
            name: "Gap B".into(),
            frame: ids.b,
            marks: ids.gap,
            authored: GAP.to_f64(),
        },
    ]
}

/// Fixture B13's two cameras, each a close-up of its own feature: camera 1 in Inspection A, 40
/// µm above the gauge's middle; camera 2 in Inspection B, 2 nm above the gap's middle. `nudge`
/// moves both across their views, in their own frames' units (an origin shift).
pub fn b13_cameras(ids: &DistantCloseups, nudge: DVec3) -> Vec<Camera> {
    vec![
        Camera {
            name: "Camera 1".into(),
            frame: ids.a,
            pos: DVec3::new(1_003.5, 2_000.0, 40.0) + nudge,
            forward: DVec3::new(0.0, 0.0, -1.0),
            up: DVec3::new(0.0, 1.0, 0.0),
        },
        Camera {
            name: "Camera 2".into(),
            frame: ids.b,
            pos: DVec3::new(500.125, 0.0, 2.0) + nudge * 0.01,
            forward: DVec3::new(0.0, 0.0, -1.0),
            up: DVec3::new(0.0, 1.0, 0.0),
        },
    ]
}

/// The chain's step measured through the common ancestor.
#[derive(Clone, Debug, PartialEq)]
pub struct ChainReading {
    /// In the deepest frame, its own units.
    pub local: Measured,
    /// In the chain's first frame, through [`CHAIN_LEVELS`] levels.
    pub through: Measured,
    /// The step as authored, in the first frame's units: [`STEP`] times the ratio of the two
    /// declared units.
    pub expected: f64,
    /// What the document's root frame answers: one more level, past the limit.
    pub beyond: Result<Measured, PathError>,
    /// The first and the deepest frames' units, metres per unit.
    pub first_unit: f64,
    pub deepest_unit: f64,
}

impl ChainReading {
    /// How far the measurement through the levels is from the authored step, first frame's
    /// units.
    pub fn error(&self) -> f64 {
        (self.through.units - self.expected).abs()
    }

    /// Whether that error is within the stated budget.
    pub fn within_budget(&self) -> bool {
        self.error() <= self.through.budget
    }
}

/// The chain's step in `doc`, if the chain is there.
pub fn read_chain(doc: &Document, chain: &NestedChain) -> Option<ChainReading> {
    let frames = DocFrames::of(doc);
    let first = *chain.frames.first()?;
    let deepest = *chain.frames.get(CHAIN_LEVELS - 1)?;
    let (f, d) = (frames.frame(first)?, frames.frame(deepest)?);
    let (a, b) = (frames.frame(chain.step[0])?, frames.frame(chain.step[1])?);
    let first_unit = frames.frames.get(f).unit.metres;
    let deepest_unit = frames.frames.get(d).unit.metres;
    Some(ChainReading {
        local: frames.measure(a, b, d).ok()?,
        through: frames.measure(a, b, f).ok()?,
        expected: STEP.to_f64() * deepest_unit / first_unit,
        beyond: frames.measure(a, b, frames.root),
        first_unit,
        deepest_unit,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scale::frame::MAX_LEVELS;
    use lince_scene::doc::{
        Coordinate, Decimal, DocOp, apply_all, distant_closeups, from_degrees, nested_chain,
    };

    fn moved_carrier(doc: &mut Document, ids: &DistantCloseups) {
        let from = doc.placements[&ids.carrier].pose;
        let to = from
            .moved_to([
                Coordinate::typed(Decimal {
                    mantissa: 1_505_978_707,
                    scale: 1,
                }),
                Coordinate::typed(Decimal {
                    mantissa: -250_000,
                    scale: 0,
                }),
                Coordinate::binary(1.0e5),
            ])
            .turned_to(from_degrees([10.0, -30.0, 75.0]));
        DocOp::Move {
            slot: ids.carrier,
            from,
            to,
        }
        .apply(doc)
        .expect("moved");
    }

    fn check(r: &Readings, features: &[Feature], doc: &Document) {
        for (fi, f) in features.iter().enumerate() {
            let unit = doc.placements[&f.frame].frame_unit().to_metres();
            let a = r.get(0, fi).expect("camera 1 reads it").local;
            let b = r.get(1, fi).expect("camera 2 reads it").local;
            assert_eq!(a, b, "{}: the same from both cameras", f.name);
            assert_eq!(a.levels, 1, "{}: measured in its own frame", f.name);
            assert!(
                (a.units - f.authored).abs() <= a.budget,
                "{}: {} against {} (budget {})",
                f.name,
                a.units,
                f.authored,
                a.budget
            );
            assert!(a.budget < f.authored * 1e-9, "{}: {}", f.name, a.budget);
            assert!((a.metres - f.authored * unit).abs() <= a.budget * unit);
        }
        // Each close-up draws its own feature within a thousandth of its size.
        for (ci, fi) in [(0, 0), (1, 1)] {
            let f = &features[fi];
            let size = f.authored * doc.placements[&f.frame].frame_unit().to_metres();
            let drawn = r
                .get(ci, fi)
                .and_then(|x| x.drawn)
                .unwrap_or_else(|| panic!("camera {} draws {}", ci + 1, f.name));
            assert!(
                (drawn - size).abs() <= size * DRAWN_LIMIT,
                "{} drawn {drawn} m, {size} m",
                f.name
            );
        }
        assert_eq!(r.shots[0].unit.metres, 1e-6, "camera 1's render unit");
        assert_eq!(r.shots[1].unit.metres, 1e-9, "camera 2's render unit");
    }

    /// Completion check 1 of stage 007: move the parent frame and measure the same local
    /// features from both cameras, against the fixture's independent dimensions and precision
    /// limits; shifting each camera's origin changes nothing either.
    #[test]
    fn moving_the_parent_frame_changes_no_measurement_from_either_camera() {
        let (mut doc, ids) = distant_closeups();
        let features = b13_features(&ids);
        let before = read(&doc, &features, &b13_cameras(&ids, DVec3::ZERO));
        check(&before, &features, &doc);

        let canonical: Vec<_> = [
            ids.a,
            ids.b,
            ids.gauge[0],
            ids.gauge[1],
            ids.gap[0],
            ids.gap[1],
        ]
        .iter()
        .map(|s| doc.placements[s].clone())
        .collect();
        moved_carrier(&mut doc, &ids);
        let after = read(&doc, &features, &b13_cameras(&ids, DVec3::ZERO));
        check(&after, &features, &doc);
        for (x, y) in before.readings.iter().zip(&after.readings) {
            assert_eq!(
                x.local, y.local,
                "bit for bit: the local frames did not move"
            );
            assert_eq!(x.drawn, y.drawn);
        }
        for (x, y) in before.shots.iter().zip(&after.shots) {
            assert_eq!(x.digest, y.digest, "each close-up draws the same list");
        }
        let still: Vec<_> = [
            ids.a,
            ids.b,
            ids.gauge[0],
            ids.gauge[1],
            ids.gap[0],
            ids.gap[1],
        ]
        .iter()
        .map(|s| doc.placements[s].clone())
        .collect();
        assert_eq!(canonical, still, "no canonical pose drifted");

        // Both cameras moved across their close-ups: the render origins shift, nothing else.
        let shifted = read(
            &doc,
            &features,
            &b13_cameras(&ids, DVec3::new(1.5, -0.75, -10.0)),
        );
        check(&shifted, &features, &doc);
        for (x, y) in before.readings.iter().zip(&shifted.readings) {
            assert_eq!(x.local, y.local);
        }
    }

    /// Completion check 2 of stage 007: the step measured through sixteen nested frames stays
    /// within the stated budget; through a seventeenth level the limit is reported instead of
    /// an answer.
    #[test]
    fn sixteen_nested_frames_answer_within_budget_and_a_seventeenth_reports_the_limit() {
        let (mut doc, _) = distant_closeups();
        let (ops, chain) = nested_chain();
        apply_all(&mut doc, &ops).expect("the chain is placed");
        let r = read_chain(&doc, &chain).expect("the chain reads");
        assert_eq!(r.through.levels, MAX_LEVELS);
        assert_eq!(r.local.levels, 1);
        assert!((r.local.units - STEP.to_f64()).abs() <= r.local.budget);
        assert!(
            r.within_budget(),
            "{} against {}: error {} over budget {}",
            r.through.units,
            r.expected,
            r.error(),
            r.through.budget
        );
        assert!(r.through.budget > 0.0);
        assert_eq!(r.beyond, Err(PathError::TooDeep(MAX_LEVELS + 1)));
        assert_eq!(r.first_unit, 100.0);
        assert_eq!(r.deepest_unit, 1e-13);
    }

    /// The budget is honest at every depth of the chain: each frame's step mark carried into
    /// each of its ancestors stays within what is stated for its levels.
    #[test]
    fn every_level_of_the_chain_stays_within_its_budget() {
        let (mut doc, _) = distant_closeups();
        let (ops, chain) = nested_chain();
        apply_all(&mut doc, &ops).expect("the chain is placed");
        let frames = DocFrames::of(&doc);
        let deepest = frames
            .frame(chain.frames[CHAIN_LEVELS - 1])
            .expect("framed");
        let unit = frames.frames.get(deepest).unit.metres;
        let (a, b) = (
            frames.frame(chain.step[0]).expect("framed"),
            frames.frame(chain.step[1]).expect("framed"),
        );
        for (k, slot) in chain.frames.iter().enumerate() {
            let within = frames.frame(*slot).expect("framed");
            let m = frames.measure(a, b, within).expect("within sixteen levels");
            assert_eq!(m.levels, CHAIN_LEVELS - k);
            let expected = STEP.to_f64() * unit / frames.frames.get(within).unit.metres;
            assert!(
                (m.units - expected).abs() <= m.budget,
                "level {k}: {} against {expected}, budget {}",
                m.units,
                m.budget
            );
        }
    }
}
