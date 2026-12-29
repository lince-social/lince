use crate::event::ItemId;
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OverlayAt {
    pub item: ItemId,
    pub at: Option<[f32; 2]>,
}

impl OverlayAt {
    pub fn centre(item: ItemId) -> OverlayAt {
        OverlayAt { item, at: None }
    }

    pub fn point(item: ItemId, at: [f32; 2]) -> OverlayAt {
        OverlayAt { item, at: Some(at) }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum OverlayShape {
    OrbitTitle {
        item: ItemId,
        text: Arc<str>,
        colour: u32,
    },
    EdgeLabel {
        a: ItemId,
        b: ItemId,
        text: Arc<str>,
        colour: u32,
    },
    Outline {
        item: ItemId,
        rect: Option<[f32; 4]>,
        colour: u32,
    },
    Outlines { colour: u32, hidden: bool },
    Line {
        a: OverlayAt,
        b: OverlayAt,
        colour: u32,
        arrow: bool,
    },
    Label {
        at: OverlayAt,
        offset: [f32; 2],
        text: Arc<str>,
        colour: u32,
    },
    Volume {
        item: ItemId,
        depth: f32,
        colour: u32,
    },
}

impl OverlayShape {
    pub fn colour_mut(&mut self) -> &mut u32 {
        match self {
            OverlayShape::OrbitTitle { colour, .. }
            | OverlayShape::EdgeLabel { colour, .. }
            | OverlayShape::Outline { colour, .. }
            | OverlayShape::Outlines { colour, .. }
            | OverlayShape::Line { colour, .. }
            | OverlayShape::Label { colour, .. }
            | OverlayShape::Volume { colour, .. } => colour,
        }
    }

    pub fn first_item(&self) -> Option<ItemId> {
        match self {
            OverlayShape::EdgeLabel { a, .. } => Some(*a),
            OverlayShape::OrbitTitle { item, .. } | OverlayShape::Outline { item, .. } => {
                Some(*item)
            }
            OverlayShape::Outlines { .. } => None,
            OverlayShape::Line { a, .. } => Some(a.item),
            OverlayShape::Label { at, .. } => Some(at.item),
            OverlayShape::Volume { item, .. } => Some(*item),
        }
    }

    pub fn text(&self) -> Option<&Arc<str>> {
        match self {
            OverlayShape::OrbitTitle { text, .. }
            | OverlayShape::EdgeLabel { text, .. }
            | OverlayShape::Label { text, .. } => Some(text),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shape_names_its_first_item_and_its_text() {
        let label = OverlayShape::EdgeLabel {
            a: 3,
            b: 4,
            text: Arc::from("supplies"),
            colour: 7,
        };
        assert_eq!(label.first_item(), Some(3));
        assert_eq!(label.text().map(|t| &**t), Some("supplies"));
        let mut all = OverlayShape::Outlines {
            colour: 1,
            hidden: false,
        };
        assert_eq!(all.first_item(), None);
        *all.colour_mut() = 9;
        assert_eq!(
            all,
            OverlayShape::Outlines {
                colour: 9,
                hidden: false
            }
        );
        assert_eq!(OverlayAt::centre(5), OverlayAt { item: 5, at: None });
        assert_eq!(OverlayAt::point(5, [1.0, 2.0]).at, Some([1.0, 2.0]));
    }
}
