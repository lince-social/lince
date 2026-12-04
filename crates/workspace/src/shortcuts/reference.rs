//! The interaction reference (parity SK9): the gestures and keys that are fixed, in six groups,
//! each entry its keys above what they do. Nothing here can be edited: what can be bound is in
//! the command list. The entries say what the interface does (the Stage's press rules, Content's
//! fields, the Operation palette).

use lince_content::rows::{NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{LayoutStyle, Sizing, Visual};
use lince_content::world::World;
use lince_controls::look::{self, BODY, INK, MUTED, SMALL};

pub const TITLE: &str = "Interaction reference";
pub const NOTE: &str =
    "These gestures and keys are fixed. Commands that can be bound are in the command list.";

/// One fixed gesture: its keys, and what it does.
pub type Entry = (&'static str, &'static str);

/// The groups, in the order shown.
pub const GROUPS: [(&str, &[Entry]); 6] = [
    (
        "Everywhere",
        &[
            ("Tab / Shift+Tab", "Focus the next / previous control"),
            ("Enter / Space", "Activate the focused button"),
            (
                "Escape",
                "Close the current popup, or cancel a move, a resize or a tool",
            ),
            ("Click", "Use a control or focus text"),
            ("Wheel", "Scroll the panel or the list under the pointer"),
        ],
    ),
    (
        "2D canvas",
        &[
            ("Drag the background", "Move the camera"),
            ("Right-drag an item", "Move the item"),
            ("Ctrl+right-click an item", "Select it, in either mode"),
            (
                "Ctrl+right-drag",
                "Select items in a rectangle, in either mode",
            ),
            ("Wheel on the background", "Zoom the canvas"),
        ],
    ),
    (
        "Edit mode",
        &[
            ("Click an item", "Select it and show its controls"),
            ("Left-drag an item", "Move it and the selected group"),
            ("Drag an edge or corner", "Resize the item"),
            (
                "Drag with an Area drawing tool",
                "Draw an Area of influence",
            ),
            ("Click with an Area target tool", "Choose the target point"),
        ],
    ),
    (
        "3D view, outside text fields",
        &[("Right-drag the scene", "Turn the camera with the pointer")],
    ),
    (
        "Text fields",
        &[
            ("Arrow keys / Home / End", "Move the caret"),
            ("Shift with caret movement", "Select text"),
            ("Ctrl+Left / Ctrl+Right", "Move by word"),
            ("Ctrl+A", "Select all text"),
            ("Ctrl+C / Ctrl+X / Ctrl+V", "Copy / cut / paste"),
            ("Ctrl+Z / Ctrl+Shift+Z or Ctrl+Y", "Undo / redo typing"),
            ("Backspace / Delete", "Delete before / after the caret"),
            ("Ctrl+Backspace / Ctrl+Delete", "Delete a word"),
            ("Click-drag text", "Select text with the pointer"),
            ("Shift+click text", "Extend the selection"),
            (
                "Double-click / triple-click text",
                "Select a word / all text",
            ),
            ("Enter in multiline text", "Insert a new line"),
        ],
    ),
    (
        "Operation",
        &[
            (
                "@ followed by a slug",
                "Find a Record; submitting sets its quantity to zero",
            ),
            ("/ followed by a command", "Find a command"),
            ("Up / Down", "Choose a suggestion"),
            ("Tab or click a suggestion", "Complete the input"),
            ("Enter", "Run the entered operation"),
        ],
    ),
];

/// The reference's rows under `parent`: each group a list named by its heading, each entry a
/// list item named "{keys}: {what it does}".
pub fn reference(w: &mut World, parent: NodeIdx) {
    look::label(w, parent, BODY, INK, TITLE);
    look::paragraph(w, parent, SMALL, MUTED, NOTE);
    for (group, entries) in GROUPS {
        let group = look::tr_text(group);
        let list = w.node(
            parent,
            NodeKind::Box,
            LayoutStyle::column().w(Sizing::Fill(1.0)).gap(4.0),
            Visual::NONE,
        );
        w.semantics(
            list,
            Semantics {
                role: Role::List,
                name: Some(group.into()),
                ..Default::default()
            },
        );
        w.label(
            list,
            LayoutStyle::default().w(Sizing::Fill(1.0)),
            look::text(BODY, INK),
            group,
        );
        for (keys, what) in entries {
            let what = look::tr_text(what);
            let entry = w.node(
                list,
                NodeKind::Box,
                LayoutStyle::column().w(Sizing::Fill(1.0)),
                Visual::NONE,
            );
            w.semantics(
                entry,
                Semantics {
                    role: Role::ListItem,
                    name: Some(format!("{keys}: {what}").into()),
                    ..Default::default()
                },
            );
            w.label(
                entry,
                LayoutStyle::default().w(Sizing::Fill(1.0)),
                look::text(SMALL, INK),
                keys,
            );
            w.label(
                entry,
                LayoutStyle::default().w(Sizing::Fill(1.0)),
                look::text(SMALL, MUTED),
                what,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn six_groups_none_empty_no_entry_twice() {
        assert_eq!(GROUPS.len(), 6);
        for (group, entries) in GROUPS {
            assert!(!entries.is_empty(), "{group}");
            for (i, (keys, what)) in entries.iter().enumerate() {
                assert!(!keys.is_empty() && !what.is_empty());
                assert!(
                    entries[i + 1..].iter().all(|(k, _)| k != keys),
                    "{group}: {keys}"
                );
            }
        }
    }
}
