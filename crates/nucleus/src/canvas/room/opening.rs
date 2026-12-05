//! Synchronous, indexed planar wall geometry for an editable rectangular doorway.
use serde::{Deserialize, Serialize};

/// Doorway edges in wall-local units. The sill is at floor level.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Opening {
    /// Horizontal coordinate of the left jamb.
    pub left: f64,
    /// Horizontal coordinate of the right jamb.
    pub right: f64,
    /// Height of the lintel above the floor.
    pub lintel: f64,
}

/// Shared vertices and triangles in wall coordinates (counterclockwise).
#[derive(Debug, Clone, PartialEq)]
pub struct Surface {
    /// Coordinates indexed by triangles and the jamb/lintel boundary.
    pub points: Vec<[f64; 2]>,
    /// Indices into the one vertex pool.
    pub triangles: Vec<[usize; 3]>,
    /// Left foot, left jamb top, right jamb top and right foot.
    pub opening: [usize; 4],
}

impl Opening {
    /// Tessellate in the calling frame. Invalid targets leave the accepted wall intact.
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

/// Accepted wall state. Revisions also advance during undo to invalidate outstanding previews.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Wall {
    width: f64,
    height: f64,
    opening: Opening,
    revision: u64,
}

/// Active gesture. Dropping it cancels all intermediate geometry.
#[derive(Debug)]
pub struct Drag {
    base: Wall,
    latest: Option<(u64, Opening)>,
}

impl Wall {
    /// Construct a wall whose initial opening is valid.
    pub fn new(width: f64, height: f64, opening: Opening) -> Option<Self> {
        opening.surface(width, height)?;
        Some(Self {
            width,
            height,
            opening,
            revision: 0,
        })
    }

    /// Current accepted opening.
    pub fn opening(&self) -> Opening {
        self.opening
    }

    /// Start an isolated preview of this wall.
    pub fn drag(&self) -> Drag {
        Drag {
            base: self.clone(),
            latest: None,
        }
    }
}
impl Drag {
    /// Draw a new request immediately. A stale request cannot replace a newer one.
    pub fn preview(&mut self, request: u64, target: Opening) -> Option<Surface> {
        if self.latest.is_some_and(|(n, _)| request <= n) {
            return None;
        }
        self.latest = Some((request, target));
        target.surface(self.base.width, self.base.height)
    }

    /// Publish only the exact final request against the captured revision.
    /// The returned inverse gesture is valid against that accepted revision alone.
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
