use super::{Command, Cx};
use lince_content::rows::NodeIdx;
use lince_content::world::World;
use lince_controls::look::{self, MUTED, SMALL};
use std::sync::Arc;

pub const LINK: &str = "Link selected Room member to this placement";

pub const ONE_ITEM: &str = "Select one existing canvas item that is a direct Room member.";
pub const ALREADY_BOUND: &str = "This scene already has a canvas binding.";
pub const JOIN_FIRST: &str = "Join the selected canvas item to a Room first.";
pub const NEEDS_IDENTITY: &str = "The item needs a saved placement identity.";
pub const NOT_A_MEMBER: &str = "Select a direct member of a valid Room in this workspace.";
pub const NOT_LOCAL: &str = "The scene bridge needs a local, ungrouped Room member.";
pub const OTHER_RECORD: &str =
    "The selected placement and canvas item have different Record bindings.";
pub const TWO_RECORDS: &str = "The selected item has two different Record bindings.";
pub const MISSING: &str = "Linked canvas placement is missing from this workspace.";
pub const RECORD_DIFFERS: &str = "The canvas Record binding differs from the linked placement.";
pub const OUT_OF_RANGE: &str = "The model position exceeds the canvas range.";
pub const NO_CANVAS: &str = "The canvas is not available.";
pub const MOVED: &str = "Moved the linked canvas placement.";
pub const SUPERSEDED: &str = "Canvas drag cancelled or superseded.";

pub const UNITS_PER_METRE: f64 = 100.0;

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub enum Link {
    Linked { placement: Arc<str>, room: Arc<str> },
    Free,
    Elsewhere,
}

pub fn linked_line(placement: &str, room: &str) -> String {
    format!("Canvas placement {placement} in Room {room}")
}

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
        assert_eq!(
            linked_line("placement_A", "placement_B"),
            "Canvas placement placement_A in Room placement_B"
        );
    }
}
