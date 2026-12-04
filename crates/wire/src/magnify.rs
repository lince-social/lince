//! Display magnification and rotation as rules: a display shown enlarged around a point, and
//! the mapping between an output's logical space, its picture and what the display shows.
//!
//! The rules are the product's (`crates/host/src/magnification.rs` and `mapping.rs`, engine-free
//! there too), restated on this core's terms:
//!
//! - **Logical** px: what the Stage lays out in, per output, from its top-left corner.
//! - The **picture**: the output's composed image, `scale` device px per logical px.
//! - **Physical** px: the display's own, after the quarter turn and the magnification.
//!
//! A magnified display shows a part of the picture ([`source`]), `1 / factor` of each side, kept
//! around the pointer and inside the picture. The Stage composes the picture as ever; the host
//! shows the part (a display plane's source rectangle on the physical session, stage DS-125).
//! Nothing here touches a device: hosts and tests share the arithmetic.

/// The least factor: nothing enlarged.
pub const MINIMUM: f32 = 1.0;
/// The greatest factor.
pub const MAXIMUM: f32 = 4.0;
/// One step of "increase" and "decrease".
pub const STEP: f32 = 0.25;

/// Whether `factor` is one a display can be asked for.
pub fn valid(factor: f32) -> bool {
    factor.is_finite() && (MINIMUM..=MAXIMUM).contains(&factor)
}

/// A change of the factor from the desktop's commands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Adjustment {
    Increase,
    Decrease,
    Reset,
}

impl Adjustment {
    /// The factor after this change of `current`, inside the range.
    pub fn factor(self, current: f32) -> f32 {
        let current = if valid(current) { current } else { MINIMUM };
        match self {
            Adjustment::Increase => (current + STEP).min(MAXIMUM),
            Adjustment::Decrease => (current - STEP).max(MINIMUM),
            Adjustment::Reset => MINIMUM,
        }
    }
}

/// A display turned by quarter turns.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum QuarterTurn {
    #[default]
    Normal,
    Clockwise90,
    UpsideDown,
    Clockwise270,
}

impl QuarterTurn {
    /// Whether width and height change places.
    pub fn swaps_axes(self) -> bool {
        matches!(self, QuarterTurn::Clockwise90 | QuarterTurn::Clockwise270)
    }

    /// The picture's size for a display of `physical` px.
    pub fn source_size(self, physical: [u32; 2]) -> [u32; 2] {
        if self.swaps_axes() {
            [physical[1], physical[0]]
        } else {
            physical
        }
    }

    /// The turn that undoes this one.
    pub fn inverse(self) -> QuarterTurn {
        match self {
            QuarterTurn::Clockwise90 => QuarterTurn::Clockwise270,
            QuarterTurn::Clockwise270 => QuarterTurn::Clockwise90,
            other => other,
        }
    }

    /// `point` of a rectangle of `size`, turned; `None` for a point that is not finite or a
    /// rectangle with no area.
    pub fn point(self, point: [f64; 2], size: [u32; 2]) -> Option<[f64; 2]> {
        if point.iter().any(|v| !v.is_finite()) || size.contains(&0) {
            return None;
        }
        let [width, height] = size.map(f64::from);
        let [x, y] = point;
        Some(match self {
            QuarterTurn::Normal => [x, y],
            QuarterTurn::Clockwise90 => [height - y, x],
            QuarterTurn::UpsideDown => [width - x, height - y],
            QuarterTurn::Clockwise270 => [y, width - x],
        })
    }
}

/// The part of a picture of `size` px that a display magnified by `factor` shows: x, y, width,
/// height in the picture's px. It is `1 / factor` of each side (at least one px), centred on
/// `anchor` (the pointer, in the picture's px) and moved inside the picture. A factor outside
/// the range, or an anchor that is not finite, shows the whole picture.
pub fn source(size: [u32; 2], factor: f32, anchor: [f64; 2]) -> [u32; 4] {
    if !valid(factor)
        || factor <= MINIMUM
        || anchor.iter().any(|v| !v.is_finite())
        || size.contains(&0)
    {
        return [0, 0, size[0], size[1]];
    }
    let mut out = [0u32; 4];
    for axis in 0..2 {
        let side = f64::from(size[axis]);
        let shown = (side / f64::from(factor)).round().clamp(1.0, side);
        let start = (anchor[axis] - shown * 0.5)
            .round()
            .clamp(0.0, side - shown);
        out[axis] = start as u32;
        out[axis + 2] = shown as u32;
    }
    out
}

/// Where a point of the picture is on a display that shows `source` of a picture of `size` px,
/// in the display's px before any turn: the part is stretched over the whole display.
pub fn displayed(point: [f64; 2], source: [u32; 4], size: [u32; 2]) -> [f64; 2] {
    std::array::from_fn(|axis| {
        let shown = f64::from(source[axis + 2].max(1));
        (point[axis] - f64::from(source[axis])) * f64::from(size[axis]) / shown
    })
}

/// The point of the picture that a display shows at `point` (its px before any turn): the
/// inverse of [`displayed`], for a touch on a magnified display.
pub fn pictured(point: [f64; 2], source: [u32; 4], size: [u32; 2]) -> [f64; 2] {
    std::array::from_fn(|axis| {
        let side = f64::from(size[axis].max(1));
        f64::from(source[axis]) + point[axis] * f64::from(source[axis + 2]) / side
    })
}

/// One output's whole mapping: logical px to the display's physical px and back, through its
/// scale, its magnification around an anchor and its quarter turn.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mapping {
    physical_size: [u32; 2],
    scale: f64,
    rotation: QuarterTurn,
    magnification: f32,
    source: [u32; 4],
    forward: [[f64; 3]; 2],
    inverse: [[f64; 3]; 2],
}

impl Mapping {
    /// The mapping of a display of `physical_size` px showing a picture of `scale` device px per
    /// logical px, turned by `rotation` and magnified by `magnification` around `anchor`
    /// (logical px).
    pub fn new(
        physical_size: [u32; 2],
        scale: f32,
        rotation: QuarterTurn,
        magnification: f32,
        anchor: [f64; 2],
    ) -> Result<Mapping, &'static str> {
        if physical_size.iter().any(|v| !(1..=16_384).contains(v))
            || !scale.is_finite()
            || !(0.5..=4.0).contains(&scale)
            || !valid(magnification)
            || anchor.iter().any(|v| !v.is_finite())
        {
            return Err("Invalid final output mapping.");
        }
        let scale = f64::from(scale);
        let picture = rotation.source_size(physical_size);
        let source = source(
            picture,
            magnification,
            [anchor[0] * scale, anchor[1] * scale],
        );
        let stretch: [f64; 2] = std::array::from_fn(|axis| {
            f64::from(picture[axis]) / f64::from(source[axis + 2].max(1))
        });
        let base = [
            [scale * stretch[0], 0.0, -f64::from(source[0]) * stretch[0]],
            [0.0, scale * stretch[1], -f64::from(source[1]) * stretch[1]],
        ];
        let physical = physical_size.map(f64::from);
        let turn = match rotation {
            QuarterTurn::Normal => [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
            QuarterTurn::Clockwise90 => [[0.0, -1.0, physical[0]], [1.0, 0.0, 0.0]],
            QuarterTurn::UpsideDown => [[-1.0, 0.0, physical[0]], [0.0, -1.0, physical[1]]],
            QuarterTurn::Clockwise270 => [[0.0, 1.0, 0.0], [-1.0, 0.0, physical[1]]],
        };
        let forward = compose(turn, base);
        let inverse =
            invert(forward).ok_or("The final output mapping is singular or nonfinite.")?;
        Ok(Mapping {
            physical_size,
            scale,
            rotation,
            magnification,
            source,
            forward,
            inverse,
        })
    }

    pub fn physical_size(&self) -> [u32; 2] {
        self.physical_size
    }

    /// The picture's size: the display's, with its sides exchanged by a quarter turn.
    pub fn picture_size(&self) -> [u32; 2] {
        self.rotation.source_size(self.physical_size)
    }

    pub fn rotation(&self) -> QuarterTurn {
        self.rotation
    }

    pub fn magnification(&self) -> f32 {
        self.magnification
    }

    /// The part of the picture shown: x, y, width, height in its px.
    pub fn source(&self) -> [u32; 4] {
        self.source
    }

    /// The device px of the picture per logical px.
    pub fn scale(&self) -> f64 {
        self.scale
    }

    pub fn logical_to_physical(&self, point: [f64; 2]) -> Option<[f64; 2]> {
        point_in(self.forward, point)
    }

    pub fn physical_to_logical(&self, point: [f64; 2]) -> Option<[f64; 2]> {
        point_in(self.inverse, point)
    }

    /// The box around a logical rectangle (x, y, width, height) on the display.
    pub fn physical_rectangle(&self, rectangle: [f64; 4]) -> Option<[f64; 4]> {
        rectangle_in(self.forward, rectangle)
    }

    /// The box around a rectangle of the display in logical px.
    pub fn logical_rectangle(&self, rectangle: [f64; 4]) -> Option<[f64; 4]> {
        rectangle_in(self.inverse, rectangle)
    }
}

fn compose(outer: [[f64; 3]; 2], inner: [[f64; 3]; 2]) -> [[f64; 3]; 2] {
    std::array::from_fn(|row| {
        [
            outer[row][0] * inner[0][0] + outer[row][1] * inner[1][0],
            outer[row][0] * inner[0][1] + outer[row][1] * inner[1][1],
            outer[row][0] * inner[0][2] + outer[row][1] * inner[1][2] + outer[row][2],
        ]
    })
}

fn invert(matrix: [[f64; 3]; 2]) -> Option<[[f64; 3]; 2]> {
    if matrix.iter().flatten().any(|v| !v.is_finite()) {
        return None;
    }
    let determinant = matrix[0][0] * matrix[1][1] - matrix[0][1] * matrix[1][0];
    if !determinant.is_finite() || determinant.abs() < f64::EPSILON {
        return None;
    }
    let linear = [
        [matrix[1][1] / determinant, -matrix[0][1] / determinant],
        [-matrix[1][0] / determinant, matrix[0][0] / determinant],
    ];
    let inverse: [[f64; 3]; 2] = std::array::from_fn(|row| {
        [
            linear[row][0],
            linear[row][1],
            -linear[row][0] * matrix[0][2] - linear[row][1] * matrix[1][2],
        ]
    });
    inverse
        .iter()
        .flatten()
        .all(|v| v.is_finite())
        .then_some(inverse)
}

fn point_in(matrix: [[f64; 3]; 2], point: [f64; 2]) -> Option<[f64; 2]> {
    if point.iter().any(|v| !v.is_finite()) {
        return None;
    }
    let result: [f64; 2] = std::array::from_fn(|axis| {
        matrix[axis][0] * point[0] + matrix[axis][1] * point[1] + matrix[axis][2]
    });
    result.iter().all(|v| v.is_finite()).then_some(result)
}

fn rectangle_in(matrix: [[f64; 3]; 2], rectangle: [f64; 4]) -> Option<[f64; 4]> {
    let low = [rectangle[0], rectangle[1]];
    let high = [rectangle[0] + rectangle[2], rectangle[1] + rectangle[3]];
    let mut least = [f64::INFINITY; 2];
    let mut most = [f64::NEG_INFINITY; 2];
    for corner in [low, [high[0], low[1]], high, [low[0], high[1]]] {
        let p = point_in(matrix, corner)?;
        for axis in 0..2 {
            least[axis] = least[axis].min(p[axis]);
            most[axis] = most[axis].max(p[axis]);
        }
    }
    Some([least[0], least[1], most[0] - least[0], most[1] - least[1]])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_factor_moves_in_steps_inside_its_range() {
        assert_eq!(Adjustment::Increase.factor(1.0), 1.25);
        assert_eq!(Adjustment::Increase.factor(3.9), 4.0);
        assert_eq!(Adjustment::Increase.factor(4.0), 4.0);
        assert_eq!(Adjustment::Decrease.factor(1.25), 1.0);
        assert_eq!(Adjustment::Decrease.factor(1.0), 1.0);
        assert_eq!(Adjustment::Reset.factor(3.5), 1.0);
        assert_eq!(Adjustment::Increase.factor(f32::NAN), 1.25);
        assert!(valid(1.0) && valid(4.0) && !valid(0.99) && !valid(4.01) && !valid(f32::INFINITY));
    }

    #[test]
    fn the_part_shown_is_centred_on_the_pointer_and_stays_inside_the_picture() {
        assert_eq!(
            source([1920, 1080], 2.0, [960.0, 540.0]),
            [480, 270, 960, 540]
        );
        assert_eq!(source([1920, 1080], 2.0, [0.0, 0.0]), [0, 0, 960, 540]);
        assert_eq!(
            source([1920, 1080], 2.0, [1919.0, 1079.0]),
            [960, 540, 960, 540]
        );
        assert_eq!(
            source([1920, 1080], 4.0, [100.0, 1000.0]),
            [0, 810, 480, 270]
        );
        assert_eq!(source([1920, 1080], 1.0, [5.0, 5.0]), [0, 0, 1920, 1080]);
        assert_eq!(source([1920, 1080], 9.0, [5.0, 5.0]), [0, 0, 1920, 1080]);
        assert_eq!(
            source([1920, 1080], 2.0, [f64::NAN, 5.0]),
            [0, 0, 1920, 1080]
        );
        assert_eq!(source([1, 1], 4.0, [0.0, 0.0]), [0, 0, 1, 1]);
    }

    #[test]
    fn a_point_of_the_picture_and_its_place_on_the_display_are_each_others_inverse() {
        let (size, part) = ([1920, 1080], [480, 270, 960, 540]);
        assert_eq!(displayed([480.0, 270.0], part, size), [0.0, 0.0]);
        assert_eq!(displayed([960.0, 540.0], part, size), [960.0, 540.0]);
        assert_eq!(displayed([1440.0, 810.0], part, size), [1920.0, 1080.0]);
        let p = [700.5, 333.25];
        let back = pictured(displayed(p, part, size), part, size);
        assert!((back[0] - p[0]).abs() < 1e-9 && (back[1] - p[1]).abs() < 1e-9);
    }

    #[test]
    fn a_mapping_takes_logical_points_to_the_display_and_back_under_every_turn() {
        for rotation in [
            QuarterTurn::Normal,
            QuarterTurn::Clockwise90,
            QuarterTurn::UpsideDown,
            QuarterTurn::Clockwise270,
        ] {
            for magnification in [1.0, 2.0, 3.25] {
                let m = Mapping::new([1920, 1080], 1.5, rotation, magnification, [300.0, 200.0])
                    .expect("a mapping");
                assert_eq!(m.picture_size(), rotation.source_size([1920, 1080]));
                for p in [[0.0, 0.0], [300.0, 200.0], [641.5, 77.25]] {
                    let there = m.logical_to_physical(p).expect("a point");
                    let back = m.physical_to_logical(there).expect("a point");
                    assert!(
                        (back[0] - p[0]).abs() < 1e-6 && (back[1] - p[1]).abs() < 1e-6,
                        "{rotation:?} {magnification} {p:?}"
                    );
                }
            }
        }
        let plain = Mapping::new([1920, 1080], 2.0, QuarterTurn::Normal, 1.0, [0.0, 0.0])
            .expect("a mapping");
        assert_eq!(plain.logical_to_physical([10.0, 20.0]), Some([20.0, 40.0]));
        assert_eq!(
            plain.physical_rectangle([10.0, 20.0, 5.0, 5.0]),
            Some([20.0, 40.0, 10.0, 10.0])
        );
        let turned = Mapping::new([1920, 1080], 1.0, QuarterTurn::UpsideDown, 1.0, [0.0, 0.0])
            .expect("a mapping");
        assert_eq!(
            turned.logical_to_physical([0.0, 0.0]),
            Some([1920.0, 1080.0])
        );
        assert!(Mapping::new([0, 1080], 1.0, QuarterTurn::Normal, 1.0, [0.0, 0.0]).is_err());
        assert!(Mapping::new([1920, 1080], 1.0, QuarterTurn::Normal, 5.0, [0.0, 0.0]).is_err());
        assert!(Mapping::new([1920, 1080], 9.0, QuarterTurn::Normal, 1.0, [0.0, 0.0]).is_err());
    }
}
