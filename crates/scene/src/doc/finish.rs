//! An exact part's feature history on its placement (Workspace 11.T01b, D10.7, D10.9, stage
//! 062): the source of a jointed part's supported finishes, kept as a field of the placement so it
//! is saved, reopened, accepted and undone like its pose and relations ([`DocOp::Shape`],
//! [`super::Field::Shape`]).
//!
//! The history is a block followed by supported operations ([`Feature`]): a straight sweep of its
//! section, an edge finish (fillet or chamfer of the four vertical edges), a shell open at the top
//! and a linear pattern of through holes. Anchors tie a relation's port to a face of the block
//! (faces 1 to 6: bottom, top, −x, +x, −y, +y), so a rebuild says whether each mate still has its
//! face. This module keeps the data and its bounds; evaluating it (the adapter's exact quantities,
//! face maps and failures) is `lince_world::exact_finish`.

use super::{DocError, DocOp, valid_text};
use crate::model::Text;

/// The most features one history holds.
pub const MAX_FEATURES: usize = 32;
/// The most anchors one shape holds.
pub const MAX_ANCHORS: usize = 16;
/// The most holes one pattern makes.
pub const MAX_PATTERN: u32 = 64;
/// The largest length a feature takes, frame units.
pub const MAX_LENGTH: f64 = 1e6;

/// The faces of the block: what anchors name.
pub const BOTTOM: u64 = 1;
pub const TOP: u64 = 2;
pub const MINUS_X: u64 = 3;
pub const PLUS_X: u64 = 4;
pub const MINUS_Y: u64 = 5;
pub const PLUS_Y: u64 = 6;

/// One operation of an exact part's history, in frame units.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Feature {
    /// The base: a block of `size` (length along x, width along y, height along z), its origin at
    /// the centre of its bottom face.
    Block { size: [f64; 3] },
    /// The block's section swept straight on along +x by `length`.
    Sweep { length: f64 },
    /// The four vertical edges rounded to `radius`.
    Fillet { radius: f64 },
    /// The four vertical edges cut back by `distance` on each face.
    Chamfer { distance: f64 },
    /// Hollowed to walls and a floor of `thickness`, open at the top.
    Shell { thickness: f64 },
    /// `count` holes of `diameter` through the floor, along x at `pitch`, centred.
    Pattern {
        count: u32,
        pitch: f64,
        diameter: f64,
    },
}

impl Feature {
    /// Its name, in lower case.
    pub fn name(&self) -> &'static str {
        match self {
            Feature::Block { .. } => "block",
            Feature::Sweep { .. } => "sweep",
            Feature::Fillet { .. } => "fillet",
            Feature::Chamfer { .. } => "chamfer",
            Feature::Shell { .. } => "shell",
            Feature::Pattern { .. } => "pattern",
        }
    }

    /// Its lengths: positive and finite in a valid history.
    fn lengths(&self) -> Vec<f64> {
        match self {
            Feature::Block { size } => size.to_vec(),
            Feature::Sweep { length } => vec![*length],
            Feature::Fillet { radius } => vec![*radius],
            Feature::Chamfer { distance } => vec![*distance],
            Feature::Shell { thickness } => vec![*thickness],
            Feature::Pattern {
                pitch, diameter, ..
            } => vec![*pitch, *diameter],
        }
    }
}

/// A relation's port tied to a face of the block.
#[derive(Clone, Debug, PartialEq)]
pub struct Anchor {
    /// The relation of the part (stage 034) whose port stands on the face.
    pub relation: Text,
    pub face: u64,
}

/// An exact part's history and its anchors.
#[derive(Clone, Debug, PartialEq)]
pub struct Shape {
    pub features: Vec<Feature>,
    pub anchors: Vec<Anchor>,
}

impl Shape {
    /// One block first and nowhere else, every length positive, finite and at most a million
    /// units, a pattern of one to 64 holes, at most 32 features and 16 anchors on faces of the
    /// block with valid, distinct relation names.
    pub fn valid(&self) -> bool {
        let block_first = matches!(self.features.first(), Some(Feature::Block { .. }))
            && !self
                .features
                .iter()
                .skip(1)
                .any(|f| matches!(f, Feature::Block { .. }));
        let lengths = self
            .features
            .iter()
            .flat_map(Feature::lengths)
            .all(|v| v.is_finite() && v > 0.0 && v <= MAX_LENGTH);
        let patterns = self.features.iter().all(|f| match f {
            Feature::Pattern { count, .. } => (1..=MAX_PATTERN).contains(count),
            _ => true,
        });
        let anchors = self.anchors.iter().enumerate().all(|(i, a)| {
            valid_text(&a.relation)
                && (BOTTOM..=PLUS_Y).contains(&a.face)
                && !self
                    .anchors
                    .iter()
                    .take(i)
                    .any(|b| b.relation == a.relation)
        });
        block_first
            && lengths
            && patterns
            && anchors
            && self.features.len() <= MAX_FEATURES
            && self.anchors.len() <= MAX_ANCHORS
    }
}

/// Checks a shape as [`DocOp::apply`] and [`super::Document::validate`] keep it.
pub(super) fn check(shape: &Shape) -> Result<(), DocError> {
    if shape.valid() {
        Ok(())
    } else {
        Err(DocError::Invalid(
            "an exact part's history starts with one block, its lengths positive and finite, with at most 32 features and 16 anchors on faces of the block",
        ))
    }
}

/// The op that gives the placement in `slot` the shape `to`, from `from` as it holds it.
pub fn reshape(slot: crate::ids::SlotId, from: Option<Shape>, to: Option<Shape>) -> DocOp {
    DocOp::Shape { slot, from, to }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plate() -> Shape {
        Shape {
            features: vec![
                Feature::Block {
                    size: [0.4, 0.05, 0.03],
                },
                Feature::Fillet { radius: 0.005 },
            ],
            anchors: vec![Anchor {
                relation: Text::from("Shoulder"),
                face: BOTTOM,
            }],
        }
    }

    #[test]
    fn a_history_starts_with_one_block_and_keeps_its_bounds() {
        assert!(plate().valid());
        let mut two_blocks = plate();
        two_blocks.features.push(Feature::Block { size: [1.0; 3] });
        assert!(!two_blocks.valid());
        let mut negative = plate();
        negative.features[1] = Feature::Fillet { radius: -0.001 };
        assert!(!negative.valid());
        let mut empty_pattern = plate();
        empty_pattern.features.push(Feature::Pattern {
            count: 0,
            pitch: 0.05,
            diameter: 0.01,
        });
        assert!(!empty_pattern.valid());
        let mut off_face = plate();
        off_face.anchors[0].face = 7;
        assert!(!off_face.valid());
        assert!(check(&plate()).is_ok());
    }
}
