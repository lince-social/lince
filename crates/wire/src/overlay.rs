//! What an item asks the Stage to draw around the items of a workspace (render's DR-101): the
//! name of a relation on its arrow, and Inspection's marks — outlines, connection lines and
//! labels. Content knows no positions, so a shape names the items it hangs on and the Stage places
//! it every frame from where they are.
//!
//! One owner's shapes are replaced whole by [`crate::ShellRequest::SetOverlay`]; an empty list
//! takes them away. The Stage draws them with prims it already draws (lines of one device px,
//! glyphs at the UI label size), in two streams of its own: arrow labels under the workspace's
//! items, everything else above them.

use crate::event::ItemId;
use std::sync::Arc;

/// A point a shape hangs on: of item `item`, in the item's own units from its top-left corner;
/// `at` `None` is the centre of its box.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OverlayAt {
    pub item: ItemId,
    pub at: Option<[f32; 2]>,
}

impl OverlayAt {
    /// The centre of `item`'s box.
    pub fn centre(item: ItemId) -> OverlayAt {
        OverlayAt { item, at: None }
    }

    /// The point `at` of `item`, in its own units from its top-left corner.
    pub fn point(item: ItemId, at: [f32; 2]) -> OverlayAt {
        OverlayAt { item, at: Some(at) }
    }
}

/// One shape of an overlay. Colours are premultiplied literals, as an arrow's
/// ([`crate::EdgeSpec::colour`]).
#[derive(Clone, Debug, PartialEq)]
pub enum OverlayShape {
    /// `text` centred on the middle of the arrow between items `a` and `b`, drawn under the
    /// workspace's items (a relation's name).
    EdgeLabel {
        a: ItemId,
        b: ItemId,
        text: Arc<str>,
        colour: u32,
    },
    /// The outline, one device px wide, of `rect` (x, y, width, height in the item's units from its
    /// top-left corner) of `item`; `rect` `None` is the item's whole box.
    Outline {
        item: ItemId,
        rect: Option<[f32; 4]>,
        colour: u32,
    },
    /// The outline of every item of the workspace that shows (`hidden` false), or of every one
    /// that is hidden — minimised, or a member of a compact group that is not the active one
    /// (`hidden` true).
    Outlines { colour: u32, hidden: bool },
    /// A line, one device px wide, between two points; `arrow` puts a head at `b`.
    Line {
        a: OverlayAt,
        b: OverlayAt,
        colour: u32,
        arrow: bool,
    },
    /// `text` on one line whose top-left corner is `offset` logical px from the point `at`.
    Label {
        at: OverlayAt,
        offset: [f32; 2],
        text: Arc<str>,
        colour: u32,
    },
    /// In a 3D view, the edges of the box that reaches `depth` of the item's units below `item`'s
    /// face: its bottom outline and its four upright edges (an Area's reach in depth). Nothing in
    /// a flat view, where the face is all there is to see.
    Volume {
        item: ItemId,
        depth: f32,
        colour: u32,
    },
}

impl OverlayShape {
    /// The shape's colour, to resolve a reference to the theme into a literal.
    pub fn colour_mut(&mut self) -> &mut u32 {
        match self {
            OverlayShape::EdgeLabel { colour, .. }
            | OverlayShape::Outline { colour, .. }
            | OverlayShape::Outlines { colour, .. }
            | OverlayShape::Line { colour, .. }
            | OverlayShape::Label { colour, .. }
            | OverlayShape::Volume { colour, .. } => colour,
        }
    }

    /// The first item the shape names (none for [`OverlayShape::Outlines`]).
    pub fn first_item(&self) -> Option<ItemId> {
        match self {
            OverlayShape::EdgeLabel { a, .. } => Some(*a),
            OverlayShape::Outline { item, .. } => Some(*item),
            OverlayShape::Outlines { .. } => None,
            OverlayShape::Line { a, .. } => Some(a.item),
            OverlayShape::Label { at, .. } => Some(at.item),
            OverlayShape::Volume { item, .. } => Some(*item),
        }
    }

    /// The text the shape draws, if it draws one.
    pub fn text(&self) -> Option<&Arc<str>> {
        match self {
            OverlayShape::EdgeLabel { text, .. } | OverlayShape::Label { text, .. } => Some(text),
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
