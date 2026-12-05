//! Sparse orbit of a selected element, addressed by its durable key and physical distance.
use super::{
    fixture,
    frame::{Decimal, ElementKey, FrameId, FrameKey, FramePose, Frames, Shape, Unit},
    view::{self, CameraPose, Lens, Picture, Scratch},
};
use crate::math::DVec3;
pub struct Orbit {
    root: FrameId,
    pub picture: Picture,
    scratch: Scratch,
}
impl Orbit {
    pub fn new(root: FrameId) -> Self {
        Self {
            root,
            picture: Picture::new(root),
            scratch: Scratch::default(),
        }
    }
    pub fn visit(
        &mut self,
        frames: &Frames,
        selection: ElementKey,
        distance_m: f64,
        toward_camera: DVec3,
    ) -> Result<(), String> {
        let (frame, e) = frames.element(selection).ok_or("Selection unavailable")?;
        if !distance_m.is_finite()
            || distance_m <= 0.
            || !toward_camera.length().is_finite()
            || toward_camera.length() < 1e-12
        {
            return Err("Invalid orbit distance or direction".into());
        }
        let dir = toward_camera.normalize_or_zero();
        let cam = CameraPose {
            frame,
            pos: e.centre + dir * (distance_m / frames.get(frame).unit.metres),
            forward: -dir,
            up: if dir.z.abs() > 0.98 {
                DVec3::Y
            } else {
                DVec3::Z
            },
        };
        self.root = view::choose_root(frames, self.root, &cam);
        view::draw(
            frames,
            &cam,
            self.root,
            Lens::default(),
            &mut self.scratch,
            &mut self.picture,
        );
        if !self.picture.ok {
            return Err("Selection and camera belong to unrelated roots".into());
        }
        Ok(())
    }
}
/// Independent invented root. Stepped relief, shelves and the measuring pin have no geographic data.
pub fn invented(widen: f64) -> (Frames, FrameId, ElementKey) {
    let mut f = Frames::new();
    let root = f.add(
        FrameKey(85),
        "Archive",
        None,
        Unit::new(Decimal::new(1, 3)),
        FramePose::at(DVec3::ZERO),
        1e8 * widen,
    );
    let mut parent = root;
    for (i, exponent) in [2, 0, -2, -3].into_iter().enumerate() {
        let reach = [1e5, 2000., 500., 25.][i];
        let frame = f.add(
            FrameKey(851 + i as u64),
            ["Plateau", "Stacks", "Shelf", "Pin"][i],
            Some(parent),
            Unit::new(Decimal::new(1, exponent)),
            FramePose::at(DVec3::new([20_000., 30., 2., 5.][i], 0., 0.)),
            reach,
        );
        if i != 3 {
            for x in -2..=2 {
                f.add_element(
                    frame,
                    "authored relief",
                    DVec3::new(f64::from(x) * reach * 0.1, reach * 0.1, -reach * 0.02),
                    Shape::Box {
                        half: DVec3::new(
                            reach * 0.05,
                            reach * 0.05,
                            reach * (0.01 + 0.002 * f64::from(x)),
                        ),
                    },
                );
            }
        }
        parent = frame;
    }
    let key = f.add_element(
        parent,
        "Measuring pin",
        DVec3::ZERO,
        Shape::Box {
            half: DVec3::new(3.5, 3.5, 7.),
        },
    );
    (f, root, key)
}
#[derive(Default, Debug, PartialEq)]
pub struct Evidence {
    pub frames: usize,
    pub selected: usize,
    pub max_rows: u32,
    pub max_bytes: u64,
    pub roots: usize,
    pub size_m: f64,
    pub digests: Vec<u64>,
}
/// Run one continuous logarithmic trajectory in both directions, including a short reversal.
pub fn replay(
    frames: &Frames,
    root: FrameId,
    key: ElementKey,
    far_m: f64,
    near_m: f64,
) -> Result<Evidence, String> {
    let (id, e) = frames.element(key).ok_or("Missing selection")?;
    let mut report = Evidence {
        size_m: e.size() * frames.get(id).unit.metres,
        ..Evidence::default()
    };
    let mut view = Orbit::new(root);
    let mut prev = root;
    for n in (0..=80)
        .chain((40..80).rev())
        .chain(41..=80)
        .chain((0..80).rev())
    {
        let distance = far_m * (near_m / far_m).powf(f64::from(n) / 80.);
        view.visit(frames, key, distance, DVec3::new(0.25, -0.68, 0.7))?;
        let p = &view.picture;
        report.frames += 1;
        report.selected += usize::from(p.entry(key).is_some());
        report.max_rows = report.max_rows.max(p.stats.rows());
        report.max_bytes = report.max_bytes.max(p.stats.bytes);
        report.roots += usize::from(prev != p.root);
        report.digests.push(p.digest());
        prev = p.root;
    }
    Ok(report)
}
pub fn paired() -> Result<String, String> {
    let (f, g) = fixture::build(1.);
    let geo = replay(&f, g.space, g.die, 3e7, 0.021)?;
    let (f, r, k) = invented(1.);
    let normal = replay(&f, r, k, 3e7, 0.021)?;
    let (f, r, k) = invented(1000.);
    let wide = replay(&f, r, k, 3e7, 0.021)?;
    let evidence = |e: &Evidence| {
        format!(
            "{} frames, {} root switches, selection drawn in {} frames, {:.6} m feature, maximum {} rows / {} bytes",
            e.frames, e.roots, e.selected, e.size_m, e.max_rows, e.max_bytes
        )
    };
    Ok(format!(
        "Globe and house: {}. Independent authored world: {}. Widened 1000×: {}; identical active draw lists: {}.",
        evidence(&geo),
        evidence(&normal),
        evidence(&wide),
        normal == wide
    ))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn independent_extent_preserves_selected_identity_and_cost() {
        let (f, r, k) = invented(1.);
        let first = replay(&f, r, k, 3e7, 0.021).unwrap();
        let (f, r, k2) = invented(1000.);
        assert_eq!(k, k2);
        assert_eq!(first, replay(&f, r, k, 3e7, 0.021).unwrap());
        assert!(first.selected > 0 && first.roots > 0);
        assert!((first.size_m - 0.007).abs() < 1e-12);
    }
}
