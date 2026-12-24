use super::{DocError, DocOp, valid_text};
use crate::model::Text;

pub const MAX_FEATURES: usize = 32;
pub const MAX_ANCHORS: usize = 16;
pub const MAX_PATTERN: u32 = 64;
pub const MAX_LENGTH: f64 = 1e6;

pub const BOTTOM: u64 = 1;
pub const TOP: u64 = 2;
pub const MINUS_X: u64 = 3;
pub const PLUS_X: u64 = 4;
pub const MINUS_Y: u64 = 5;
pub const PLUS_Y: u64 = 6;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Feature {
    Block { size: [f64; 3] },
    Sweep { length: f64 },
    Fillet { radius: f64 },
    Chamfer { distance: f64 },
    Shell { thickness: f64 },
    Pattern {
        count: u32,
        pitch: f64,
        diameter: f64,
    },
}

impl Feature {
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

#[derive(Clone, Debug, PartialEq)]
pub struct Anchor {
    pub relation: Text,
    pub face: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Shape {
    pub features: Vec<Feature>,
    pub anchors: Vec<Anchor>,
}

impl Shape {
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

pub(super) fn check(shape: &Shape) -> Result<(), DocError> {
    if shape.valid() {
        Ok(())
    } else {
        Err(DocError::Invalid(
            "an exact part's history starts with one block, its lengths positive and finite, with at most 32 features and 16 anchors on faces of the block",
        ))
    }
}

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
