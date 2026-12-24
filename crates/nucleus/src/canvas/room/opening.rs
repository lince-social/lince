use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Opening {
    pub left: f64,
    pub right: f64,
    pub lintel: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Surface {
    pub points: Vec<[f64; 2]>,
    pub triangles: Vec<[usize; 3]>,
    pub opening: [usize; 4],
}

impl Opening {
    pub fn surface(self, width: f64, height: f64) -> Option<Surface> {
        let Self {
            left,
            right,
            lintel,
        } = self;
        if !width.is_finite()
            || !height.is_finite()
            || !(0.0 < left && left < right && right < width && 0.0 < lintel && lintel < height)
        {
            return None;
        }
        let mut points = Vec::with_capacity(12);
        for y in [0., lintel, height] {
            for x in [0., left, right, width] {
                points.push([x, y]);
            }
        }
        let mut triangles = Vec::with_capacity(10);
        for n in [0, 2, 4, 5, 6] {
            triangles.extend([[n, n + 1, n + 5], [n, n + 5, n + 4]]);
        }
        Some(Surface {
            points,
            triangles,
            opening: [1, 5, 6, 2],
        })
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Wall {
    width: f64,
    height: f64,
    opening: Opening,
    revision: u64,
}

#[derive(Debug)]
pub struct Drag {
    base: Wall,
    latest: Option<(u64, Opening)>,
}

impl Wall {
    pub fn new(width: f64, height: f64, opening: Opening) -> Option<Self> {
        opening.surface(width, height)?;
        Some(Self {
            width,
            height,
            opening,
            revision: 0,
        })
    }

    pub fn opening(&self) -> Opening {
        self.opening
    }

    pub fn drag(&self) -> Drag {
        Drag {
            base: self.clone(),
            latest: None,
        }
    }
}
impl Drag {
    pub fn preview(&mut self, request: u64, target: Opening) -> Option<Surface> {
        if self.latest.is_some_and(|(n, _)| request <= n) {
            return None;
        }
        self.latest = Some((request, target));
        target.surface(self.base.width, self.base.height)
    }

    pub fn commit(self, wall: &mut Wall, request: u64) -> Option<Drag> {
        let (latest, target) = self.latest?;
        if *wall != self.base || request != latest {
            return None;
        }
        target.surface(wall.width, wall.height)?;
        let original = wall.opening;
        wall.revision = wall.revision.checked_add(1)?;
        wall.opening = target;
        Some(Drag {
            base: wall.clone(),
            latest: Some((request, original)),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn applies_final_request_once_and_undoes_with_shared_edges() {
        let initial = Opening {
            left: 1.,
            right: 3.,
            lintel: 2.,
        };
        let mut wall = Wall::new(10., 5., initial).unwrap();
        let mut drag = wall.drag();
        let mut stale = wall.drag();
        stale.preview(4, initial).unwrap();
        let mut target = initial;
        for request in 1..=3 {
            target.right += 0.25;
            let mesh = drag.preview(request, target).unwrap();
            assert_eq!(mesh.points[mesh.opening[2]], [target.right, 2.]);
            assert_eq!(mesh.triangles.len(), 10);
        }
        assert!(drag.preview(2, initial).is_none());
        let inverse = drag.commit(&mut wall, 3).unwrap();
        assert!(stale.commit(&mut wall, 4).is_none());
        assert_eq!(wall.opening(), target);
        inverse.commit(&mut wall, 3).unwrap();
        assert_eq!(wall.opening(), initial);
    }
}
