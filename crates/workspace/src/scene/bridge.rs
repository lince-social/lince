//! The link between a scene placement and a canvas item in a Room (parity EM61, EM62; EL-64):
//! the scene's root uses one Room's frame, and one placement of it stands for one direct member
//! of that Room. Once linked, the placement's metres and the item's place follow each other:
//! "Apply", undo and redo move the item; dragging the item records a scene edit; selecting the
//! item selects its placement.
//!
//! The components build the line or the button ([`controls`]) and hold the words; which item is
//! selected, what Room it is in and where it stands are the Program's and the Stage's.

use super::{Command, Cx};
use lince_content::rows::NodeIdx;
use lince_content::world::World;
use lince_controls::look::{self, MUTED, SMALL};
use std::sync::Arc;

pub const LINK: &str = "Link selected Room member to this placement";

// Why a link is refused or lost (EM61); the Program says them.
pub const ONE_ITEM: &str = "Select one existing canvas item that is a direct Room member.";
pub const ALREADY_BOUND: &str = "This scene already has a canvas binding.";
pub const JOIN_FIRST: &str = "Join the selected canvas item to a Room first.";
pub const NEEDS_IDENTITY: &str = "The item needs a saved placement identity.";
pub const NOT_A_MEMBER: &str = "Select a direct member of a valid Room in this workspace.";
pub const NOT_LOCAL: &str = "The scene bridge needs a local, ungrouped Room member.";
pub const OTHER_RECORD: &str = "The selected placement and canvas item have different Record bindings.";
pub const TWO_RECORDS: &str = "The selected item has two different Record bindings.";
pub const MISSING: &str = "Linked canvas placement is missing from this workspace.";
pub const RECORD_DIFFERS: &str = "The canvas Record binding differs from the linked placement.";
pub const OUT_OF_RANGE: &str = "The model position exceeds the canvas range.";
pub const NO_CANVAS: &str = "The canvas is not available.";
// A drag of the linked item (EM62).
pub const MOVED: &str = "Moved the linked canvas placement.";
pub const SUPERSEDED: &str = "Canvas drag cancelled or superseded.";

/// Canvas units in one metre of a scene.
pub const UNITS_PER_METRE: f64 = 100.0;

/// How the selected placement stands to the canvas.
#[derive(Clone, Debug, PartialEq)]
pub enum Link {
    /// It is the placement the scene's binding names.
    Linked { placement: Arc<str>, room: Arc<str> },
    /// The scene has no binding: this placement can be linked.
    Free,
    /// The scene's binding names another placement.
    Elsewhere,
}

/// "Canvas placement {placement} in Room {room}".
pub fn linked_line(placement: &str, room: &str) -> String {
    format!("Canvas placement {placement} in Room {room}")
}

/// Builds the link's line or its button under `page`.
pub fn controls(w: &mut World, page: NodeIdx, cx: &Cx, link: &Link) {
    match link {
        Link::Linked { placement, room } => {
            look::paragraph(w, page, SMALL, MUTED, &linked_line(placement, room));
        }
        Link::Free => {
            cx.button(w, page, LINK, Command::Link);
        }
        Link::Elsewhere => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_link_names_the_placement_and_its_room() {
        assert_eq!(linked_line("placement_A", "placement_B"), "Canvas placement placement_A in Room placement_B");
    }
}
