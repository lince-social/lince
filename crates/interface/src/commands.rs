use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use lince_workspace::keys::{self, Bindings, Chord, CommandDef, ModKey, Scope};
use lince_workspace::palette::CommandRow;

const TABLE: &[(&str, &str, Scope, &str, bool)] = &[
    (
        "view.overview",
        "Overview",
        Scope::Desktop,
        "Mod+Shift+Space",
        false,
    ),
    (
        "view.tiled",
        "Tiled view",
        Scope::Desktop,
        "Mod+Space",
        false,
    ),
    ("view.spatial", "3D view", Scope::Desktop, "", false),
    ("view.flat", "Flat view", Scope::Desktop, "", false),
    (
        "view.zoom-out",
        "Zoom out",
        Scope::Desktop,
        "Mod+Minus",
        false,
    ),
    (
        "view.zoom-in",
        "Zoom in",
        Scope::Desktop,
        "Mod+Shift+Equal",
        false,
    ),
    (
        "pointer.move",
        "Move an item with the mouse",
        Scope::Desktop,
        "Mod+MouseLeft",
        true,
    ),
    (
        "pointer.resize",
        "Resize an item with the mouse",
        Scope::Desktop,
        "Mod+MouseRight",
        true,
    ),
    (
        "focus.recent",
        "Next recent window",
        Scope::Desktop,
        "Alt+Tab",
        false,
    ),
    (
        "focus.recent-previous",
        "Previous recent window",
        Scope::Desktop,
        "Alt+Shift+Tab",
        false,
    ),
    (
        "edit.toggle",
        "Toggle desktop edit mode",
        Scope::Desktop,
        "Mod+E",
        false,
    ),
    ("edit.undo", "Undo", Scope::Desktop, "Ctrl+Z", false),
    ("edit.redo", "Redo", Scope::Desktop, "Ctrl+Shift+Z", false),
    (
        "focus.toggle",
        "Focus / Unfocus",
        Scope::Desktop,
        "Mod+Backspace",
        false,
    ),
    (
        "selection.delete",
        "Delete selected Sands or Castles",
        Scope::Interface,
        "Delete",
        false,
    ),
    (
        "item.pin-toggle",
        "Pin to screen / Unpin",
        Scope::Interface,
        "",
        false,
    ),
    (
        "item.bring-to-front",
        "Bring to front",
        Scope::Interface,
        "",
        false,
    ),
    (
        "item.bring-forward",
        "Bring forward",
        Scope::Interface,
        "",
        false,
    ),
    (
        "item.send-backward",
        "Send backward",
        Scope::Interface,
        "",
        false,
    ),
    (
        "item.send-to-back",
        "Send to back",
        Scope::Interface,
        "",
        false,
    ),
    (
        "edit.toggle-native",
        "Toggle edit mode",
        Scope::Interface,
        "Alt+E",
        false,
    ),
    (
        "operation.open-native",
        "Open Operation",
        Scope::Interface,
        "Ctrl+K",
        false,
    ),
    (
        "effect.edit",
        "Edit the selected Record's effect",
        Scope::Interface,
        "",
        false,
    ),
    (
        "camera.forward",
        "Move forward in 3D",
        Scope::Canvas3d,
        "W",
        false,
    ),
    (
        "camera.backward",
        "Move backward in 3D",
        Scope::Canvas3d,
        "S",
        false,
    ),
    (
        "camera.left",
        "Move left in 3D",
        Scope::Canvas3d,
        "A",
        false,
    ),
    (
        "camera.right",
        "Move right in 3D",
        Scope::Canvas3d,
        "D",
        false,
    ),
    (
        "camera.down",
        "Move down in 3D",
        Scope::Canvas3d,
        "Q",
        false,
    ),
    ("camera.use", "Use the doorway ahead", Scope::Canvas3d, "F", false),
    ("camera.jump", "Jump, climb or double-tap for flight", Scope::Canvas3d, "Space", false),
    ("camera.up", "Move up in 3D", Scope::Canvas3d, "E", false),
    (
        "camera.turn-left",
        "Turn left in 3D",
        Scope::Canvas3d,
        "Left",
        false,
    ),
    (
        "camera.turn-right",
        "Turn right in 3D",
        Scope::Canvas3d,
        "Right",
        false,
    ),
    (
        "camera.look-up",
        "Look up in 3D",
        Scope::Canvas3d,
        "Up",
        false,
    ),
    (
        "camera.look-down",
        "Look down in 3D",
        Scope::Canvas3d,
        "Down",
        false,
    ),
    (
        "camera.roll-left",
        "Roll left in 3D",
        Scope::Canvas3d,
        "Z",
        false,
    ),
    (
        "camera.roll-right",
        "Roll right in 3D",
        Scope::Canvas3d,
        "C",
        false,
    ),
    (
        "focus.left",
        "Focus the item on the left",
        Scope::Desktop,
        "Mod+H",
        false,
    ),
    (
        "focus.down",
        "Focus the item below",
        Scope::Desktop,
        "Mod+J",
        false,
    ),
    (
        "focus.up",
        "Focus the item above",
        Scope::Desktop,
        "Mod+K",
        false,
    ),
    (
        "focus.right",
        "Focus the item on the right",
        Scope::Desktop,
        "Mod+L",
        false,
    ),
    (
        "item.move-left",
        "Move the focused item left",
        Scope::Desktop,
        "Mod+Shift+H",
        false,
    ),
    (
        "item.move-down",
        "Move the focused item down",
        Scope::Desktop,
        "Mod+Shift+J",
        false,
    ),
    (
        "item.move-up",
        "Move the focused item up",
        Scope::Desktop,
        "Mod+Shift+K",
        false,
    ),
    (
        "item.move-right",
        "Move the focused item right",
        Scope::Desktop,
        "Mod+Shift+L",
        false,
    ),
    (
        "layout.toggle-tiling",
        "Toggle workspace tiling",
        Scope::Desktop,
        "Mod+T",
        false,
    ),
    ("layout.free", "Free layout", Scope::Desktop, "", false),
    (
        "layout.columns",
        "Scrolling columns",
        Scope::Desktop,
        "",
        false,
    ),
    ("layout.row", "One row", Scope::Desktop, "", false),
    ("layout.column", "One column", Scope::Desktop, "", false),
    ("layout.grid", "Grid", Scope::Desktop, "", false),
    (
        "item.cycle-width-back",
        "Cycle window width back",
        Scope::Desktop,
        "Mod+Shift+R",
        false,
    ),
    (
        "item.minimize",
        "Minimise the focused item",
        Scope::Desktop,
        "",
        false,
    ),
    (
        "item.move-left-arrow",
        "Move the focused item left with an arrow key",
        Scope::Desktop,
        "Mod+Shift+Left",
        false,
    ),
    (
        "item.move-down-arrow",
        "Move the focused item down with an arrow key",
        Scope::Desktop,
        "Mod+Shift+Down",
        false,
    ),
    (
        "item.move-up-arrow",
        "Move the focused item up with an arrow key",
        Scope::Desktop,
        "Mod+Shift+Up",
        false,
    ),
    (
        "item.move-right-arrow",
        "Move the focused item right with an arrow key",
        Scope::Desktop,
        "Mod+Shift+Right",
        false,
    ),
    (
        "item.cycle-width",
        "Cycle window width",
        Scope::Desktop,
        "Mod+R",
        false,
    ),
    (
        "item.shrink-width",
        "Decrease item width",
        Scope::Desktop,
        "",
        false,
    ),
    (
        "item.grow-width",
        "Increase item width",
        Scope::Desktop,
        "",
        false,
    ),
    (
        "item.shrink-height",
        "Decrease item or row height",
        Scope::Desktop,
        "",
        false,
    ),
    (
        "item.grow-height",
        "Increase item or row height",
        Scope::Desktop,
        "",
        false,
    ),
    (
        "row.cycle-height",
        "Cycle row height",
        Scope::Desktop,
        "",
        false,
    ),
    (
        "item.toggle-floating",
        "Toggle floating for the focused item",
        Scope::Desktop,
        "Mod+Shift+T",
        false,
    ),
    (
        "item.fullscreen",
        "Toggle fullscreen for the focused item",
        Scope::Desktop,
        "Mod+Shift+F",
        false,
    ),
    (
        "item.windowed-fullscreen",
        "Windowed fullscreen",
        Scope::Park,
        "",
        false,
    ),
    (
        "item.group-create",
        "Create a compact group",
        Scope::Desktop,
        "",
        false,
    ),
    (
        "item.group-add",
        "Add items to this compact group",
        Scope::Desktop,
        "",
        false,
    ),
    (
        "item.group-next",
        "Select next compact member",
        Scope::Desktop,
        "",
        false,
    ),
    (
        "item.group-previous",
        "Select previous compact member",
        Scope::Desktop,
        "",
        false,
    ),
    (
        "item.group-earlier",
        "Move compact member earlier",
        Scope::Desktop,
        "",
        false,
    ),
    (
        "item.group-later",
        "Move compact member later",
        Scope::Desktop,
        "",
        false,
    ),
    (
        "item.group-detach",
        "Remove item from compact group",
        Scope::Desktop,
        "",
        false,
    ),
    (
        "item.group-dissolve",
        "Ungroup compact members",
        Scope::Desktop,
        "",
        false,
    ),
    (
        "item.group-join-left",
        "Join the tile on the left as a compact member",
        Scope::Desktop,
        "",
        false,
    ),
    (
        "item.group-join-right",
        "Join the tile on the right as a compact member",
        Scope::Desktop,
        "",
        false,
    ),
    (
        "item.scratch-mark",
        "Mark this item as scratch",
        Scope::Desktop,
        "",
        false,
    ),
    (
        "item.scratch-show",
        "Show a scratch item here",
        Scope::Desktop,
        "",
        false,
    ),
    (
        "item.scratch-hide",
        "Hide this scratch item",
        Scope::Desktop,
        "",
        false,
    ),
    (
        "item.scratch-unmark",
        "Unmark scratch and restore its home",
        Scope::Desktop,
        "",
        false,
    ),
    (
        "accessibility.magnification-increase",
        "Increase display magnification",
        Scope::Park,
        "",
        false,
    ),
    (
        "accessibility.magnification-decrease",
        "Decrease display magnification",
        Scope::Park,
        "",
        false,
    ),
    (
        "accessibility.magnification-reset",
        "Reset display magnification to 1×",
        Scope::Park,
        "",
        false,
    ),
    (
        "item.maximize",
        "Toggle maximize for the focused item",
        Scope::Desktop,
        "Mod+F",
        false,
    ),
    (
        "operation.open",
        "Open desktop Operation",
        Scope::Desktop,
        "Mod+P",
        false,
    ),
    (
        "focus.left-arrow",
        "Focus left with an arrow key",
        Scope::Desktop,
        "Mod+Left",
        false,
    ),
    (
        "focus.down-arrow",
        "Focus down with an arrow key",
        Scope::Desktop,
        "Mod+Down",
        false,
    ),
    (
        "focus.up-arrow",
        "Focus up with an arrow key",
        Scope::Desktop,
        "Mod+Up",
        false,
    ),
    (
        "focus.right-arrow",
        "Focus right with an arrow key",
        Scope::Desktop,
        "Mod+Right",
        false,
    ),
    (
        "item.close",
        "Close the focused program window",
        Scope::Desktop,
        "Mod+Q",
        false,
    ),
    (
        "workspace.select-1",
        "Select workspace 1",
        Scope::Desktop,
        "Mod+1",
        false,
    ),
    (
        "workspace.select-2",
        "Select workspace 2",
        Scope::Desktop,
        "Mod+2",
        false,
    ),
    (
        "workspace.select-3",
        "Select workspace 3",
        Scope::Desktop,
        "Mod+3",
        false,
    ),
    (
        "workspace.select-4",
        "Select workspace 4",
        Scope::Desktop,
        "Mod+4",
        false,
    ),
    (
        "workspace.select-5",
        "Select workspace 5",
        Scope::Desktop,
        "Mod+5",
        false,
    ),
    (
        "workspace.select-6",
        "Select workspace 6",
        Scope::Desktop,
        "Mod+6",
        false,
    ),
    (
        "workspace.select-7",
        "Select workspace 7",
        Scope::Desktop,
        "Mod+7",
        false,
    ),
    (
        "workspace.select-8",
        "Select workspace 8",
        Scope::Desktop,
        "Mod+8",
        false,
    ),
    (
        "workspace.select-9",
        "Select workspace 9",
        Scope::Desktop,
        "Mod+9",
        false,
    ),
    (
        "workspace.previous",
        "Previous workspace",
        Scope::Desktop,
        "",
        false,
    ),
    (
        "workspace.next",
        "Next workspace",
        Scope::Desktop,
        "",
        false,
    ),
    (
        "workspace.back",
        "Back to the workspace shown before",
        Scope::Desktop,
        "",
        false,
    ),
    (
        "workspace.move-earlier",
        "Move workspace earlier",
        Scope::Desktop,
        "",
        false,
    ),
    (
        "workspace.move-later",
        "Move workspace later",
        Scope::Desktop,
        "",
        false,
    ),
    (
        "item.move-to-workspace-1",
        "Move the selection to workspace 1",
        Scope::Desktop,
        "Mod+Shift+1",
        false,
    ),
    (
        "item.move-to-workspace-2",
        "Move the selection to workspace 2",
        Scope::Desktop,
        "Mod+Shift+2",
        false,
    ),
    (
        "item.move-to-workspace-3",
        "Move the selection to workspace 3",
        Scope::Desktop,
        "Mod+Shift+3",
        false,
    ),
    (
        "item.move-to-workspace-4",
        "Move the selection to workspace 4",
        Scope::Desktop,
        "Mod+Shift+4",
        false,
    ),
    (
        "item.move-to-workspace-5",
        "Move the selection to workspace 5",
        Scope::Desktop,
        "Mod+Shift+5",
        false,
    ),
    (
        "item.move-to-workspace-6",
        "Move the selection to workspace 6",
        Scope::Desktop,
        "Mod+Shift+6",
        false,
    ),
    (
        "item.move-to-workspace-7",
        "Move the selection to workspace 7",
        Scope::Desktop,
        "Mod+Shift+7",
        false,
    ),
    (
        "item.move-to-workspace-8",
        "Move the selection to workspace 8",
        Scope::Desktop,
        "Mod+Shift+8",
        false,
    ),
    (
        "item.move-to-workspace-9",
        "Move the selection to workspace 9",
        Scope::Desktop,
        "Mod+Shift+9",
        false,
    ),
    (
        "item.workspace-1",
        "Move item to workspace 1",
        Scope::Desktop,
        "",
        false,
    ),
    (
        "item.workspace-2",
        "Move item to workspace 2",
        Scope::Desktop,
        "",
        false,
    ),
    (
        "item.workspace-3",
        "Move item to workspace 3",
        Scope::Desktop,
        "",
        false,
    ),
    (
        "item.workspace-4",
        "Move item to workspace 4",
        Scope::Desktop,
        "",
        false,
    ),
    (
        "item.workspace-5",
        "Move item to workspace 5",
        Scope::Desktop,
        "",
        false,
    ),
    (
        "item.workspace-6",
        "Move item to workspace 6",
        Scope::Desktop,
        "",
        false,
    ),
    (
        "item.workspace-7",
        "Move item to workspace 7",
        Scope::Desktop,
        "",
        false,
    ),
    (
        "item.workspace-8",
        "Move item to workspace 8",
        Scope::Desktop,
        "",
        false,
    ),
    (
        "item.workspace-9",
        "Move item to workspace 9",
        Scope::Desktop,
        "",
        false,
    ),
    (
        "focus.monitor-left",
        "Focus the monitor on the left",
        Scope::Park,
        "Mod+Y",
        false,
    ),
    (
        "focus.monitor-down",
        "Focus the monitor below",
        Scope::Park,
        "Mod+U",
        false,
    ),
    (
        "focus.monitor-up",
        "Focus the monitor above",
        Scope::Park,
        "Mod+I",
        false,
    ),
    (
        "focus.monitor-right",
        "Focus the monitor on the right",
        Scope::Park,
        "Mod+O",
        false,
    ),
    (
        "item.monitor-left",
        "Move the focused item to the left monitor",
        Scope::Park,
        "Mod+Shift+Y",
        false,
    ),
    (
        "item.monitor-down",
        "Move the focused item to the monitor below",
        Scope::Park,
        "Mod+Shift+U",
        false,
    ),
    (
        "item.monitor-up",
        "Move the focused item to the monitor above",
        Scope::Park,
        "Mod+Shift+I",
        false,
    ),
    (
        "item.monitor-right",
        "Move the focused item to the right monitor",
        Scope::Park,
        "Mod+Shift+O",
        false,
    ),
    (
        "row.monitor-left",
        "Move row to the left monitor",
        Scope::Park,
        "",
        false,
    ),
    (
        "row.monitor-down",
        "Move row to the monitor below",
        Scope::Park,
        "",
        false,
    ),
    (
        "row.monitor-up",
        "Move row to the monitor above",
        Scope::Park,
        "",
        false,
    ),
    (
        "row.monitor-right",
        "Move row to the right monitor",
        Scope::Park,
        "",
        false,
    ),
    (
        "workspace.monitor-left",
        "Move the workspace to the left monitor",
        Scope::Park,
        "",
        false,
    ),
    (
        "workspace.monitor-down",
        "Move the workspace to the monitor below",
        Scope::Park,
        "",
        false,
    ),
    (
        "workspace.monitor-up",
        "Move the workspace to the monitor above",
        Scope::Park,
        "",
        false,
    ),
    (
        "workspace.monitor-right",
        "Move the workspace to the right monitor",
        Scope::Park,
        "",
        false,
    ),
    (
        "window.properties",
        "Window properties",
        Scope::Desktop,
        "",
        false,
    ),
    (
        "window.reapply-opening",
        "Reapply opening rules",
        Scope::Park,
        "",
        false,
    ),
    (
        "launch.terminal",
        "Open the chosen terminal",
        Scope::Park,
        "Mod+N",
        false,
    ),
    (
        "launch.launcher",
        "Open the chosen application launcher",
        Scope::Park,
        "Mod+D",
        false,
    ),
    (
        "launch.startup",
        "Run the session startup program",
        Scope::Park,
        "",
        false,
    ),
    (
        "launch.stop-startup",
        "Stop the session startup program",
        Scope::Park,
        "",
        false,
    ),
    (
        "session.lock",
        "Request the chosen screen locker",
        Scope::Park,
        "Mod+Escape",
        false,
    ),
    (
        "session.logout",
        "Log out of Park",
        Scope::Park,
        "Mod+Shift+E",
        false,
    ),
    (
        "hardware.brightness-down",
        "Decrease brightness",
        Scope::Park,
        "XF86MonBrightnessDown",
        false,
    ),
    (
        "hardware.brightness-up",
        "Increase brightness",
        Scope::Park,
        "XF86MonBrightnessUp",
        false,
    ),
    (
        "hardware.volume-down",
        "Decrease volume",
        Scope::Park,
        "XF86AudioLowerVolume",
        false,
    ),
    (
        "hardware.volume-up",
        "Increase volume",
        Scope::Park,
        "XF86AudioRaiseVolume",
        false,
    ),
    (
        "hardware.volume-mute",
        "Toggle audio mute",
        Scope::Park,
        "XF86AudioMute",
        false,
    ),
    (
        "hardware.microphone-mute",
        "Toggle microphone mute",
        Scope::Park,
        "XF86AudioMicMute",
        false,
    ),
    (
        "media.play-pause",
        "Play or pause media",
        Scope::Park,
        "XF86AudioPlay",
        false,
    ),
    (
        "media.next",
        "Next media track",
        Scope::Park,
        "XF86AudioNext",
        false,
    ),
    (
        "media.previous",
        "Previous media track",
        Scope::Park,
        "XF86AudioPrev",
        false,
    ),
    (
        "capture.screen",
        "Capture the screen",
        Scope::Park,
        "Print",
        false,
    ),
    (
        "capture.region",
        "Capture a region",
        Scope::Park,
        "Ctrl+Print",
        false,
    ),
    (
        "launch.editor",
        "Open the chosen editor",
        Scope::Park,
        "",
        false,
    ),
    (
        "hardware.display-off",
        "Turn displays off",
        Scope::Park,
        "",
        false,
    ),
    (
        "hardware.display-on",
        "Turn displays on",
        Scope::Park,
        "",
        false,
    ),
    (
        "item.behavior",
        "Behavior for the selection",
        Scope::Interface,
        "",
        false,
    ),
    (
        "item.save-castle",
        "Save as Custom Castle",
        Scope::Interface,
        "Ctrl+Shift+S",
        false,
    ),
    (
        "record.quantity",
        "Hold and type a quantity for the selection",
        Scope::Desktop,
        "Mod+X",
        false,
    ),
    (
        "record.negative",
        "Set selected quantities to −1",
        Scope::Desktop,
        "Ctrl+Alt+X",
        false,
    ),
    (
        "record.zero",
        "Set selected quantities to zero",
        Scope::Desktop,
        "Ctrl+Alt+Z",
        false,
    ),
    (
        "record.positive",
        "Set selected quantities to 1",
        Scope::Desktop,
        "Ctrl+Alt+A",
        false,
    ),
    (
        "record.stash",
        "Choose a saved assertion",
        Scope::Desktop,
        "Mod+Ctrl+Space",
        false,
    ),
    (
        "record.previous",
        "Previous saved assertion",
        Scope::Desktop,
        "Mod+Ctrl+Left",
        false,
    ),
    (
        "record.next",
        "Next saved assertion",
        Scope::Desktop,
        "Mod+Ctrl+Right",
        false,
    ),
    (
        "record.apply",
        "Apply the active assertion to the selection",
        Scope::Desktop,
        "",
        false,
    ),
    (
        "record.retract",
        "Remove the active assertion from the selection",
        Scope::Desktop,
        "",
        false,
    ),
    (
        "record.undo",
        "Undo a Record edit",
        Scope::Desktop,
        "Mod+Z",
        false,
    ),
    (
        "record.redo",
        "Redo a Record edit",
        Scope::Desktop,
        "Mod+Shift+Z",
        false,
    ),
    (
        "record.link",
        "Click to assert or drag to link",
        Scope::Desktop,
        "Mod+Ctrl+MouseLeft",
        true,
    ),
    (
        "record.cut",
        "Drag across relationships to cut them",
        Scope::Desktop,
        "Mod+Shift+MouseLeft",
        true,
    ),
];

pub fn table() -> Vec<CommandDef> {
    TABLE
        .iter()
        .map(|&(id, name, scope, default, mouse)| CommandDef {
            id: Arc::from(id),
            name: Arc::from(name),
            scope,
            default: keys::parse(default).ok().flatten(),
            mouse,
        })
        .collect()
}

pub fn stage_command(id: &str) -> Option<u32> {
    use lince_wire::screen::command;
    match id {
        "view.overview" => Some(command::OPEN_OVERVIEW),
        "view.zoom-in" => Some(command::ZOOM_IN),
        "view.zoom-out" => Some(command::ZOOM_OUT),
        "selection.delete" => Some(command::DELETE_SELECTION),
        "record.quantity" => Some(command::RECORD_QUANTITY),
        "record.negative" => Some(command::RECORD_NEGATIVE),
        "record.zero" => Some(command::RECORD_ZERO),
        "record.positive" => Some(command::RECORD_POSITIVE),
        "record.stash" => Some(command::RECORD_STASH),
        "record.previous" => Some(command::RECORD_PREVIOUS),
        "record.next" => Some(command::RECORD_NEXT),
        "record.apply" => Some(command::RECORD_APPLY),
        "record.retract" => Some(command::RECORD_RETRACT),
        "record.undo" => Some(command::RECORD_UNDO),
        "record.redo" => Some(command::RECORD_REDO),
        "record.link" => Some(command::RECORD_LINK),
        "record.cut" => Some(command::RECORD_CUT),
        "operation.open-native" | "operation.open" => Some(command::OPEN_OPERATION),
        "item.close" => Some(command::CLOSE_FOCUSED_WINDOW),
        "edit.undo" => Some(command::UNDO),
        "edit.redo" => Some(command::REDO),
        "item.pin-toggle" => Some(command::PIN_TOGGLE),
        "item.bring-to-front" => Some(command::BRING_TO_FRONT),
        "item.bring-forward" => Some(command::BRING_FORWARD),
        "item.send-backward" => Some(command::SEND_BACKWARD),
        "item.send-to-back" => Some(command::SEND_TO_BACK),
        "focus.toggle" => Some(command::FOCUS_TOGGLE),
        "pointer.move" => Some(command::POINTER_MOVE),
        "pointer.resize" => Some(command::POINTER_RESIZE),
        "view.tiled" => Some(command::TILED_VIEW),
        "layout.toggle-tiling" => Some(command::TOGGLE_TILING),
        "layout.free" => Some(command::LAYOUT_FREE),
        "layout.columns" => Some(command::LAYOUT_COLUMNS),
        "layout.row" => Some(command::LAYOUT_ROW),
        "layout.column" => Some(command::LAYOUT_COLUMN),
        "layout.grid" => Some(command::LAYOUT_GRID),
        "item.cycle-width" => Some(command::COLUMN_WIDTH_NEXT),
        "item.cycle-width-back" => Some(command::COLUMN_WIDTH_PREVIOUS),
        "item.shrink-width" => Some(command::ITEM_WIDTH_SHRINK),
        "item.grow-width" => Some(command::ITEM_WIDTH_GROW),
        "item.shrink-height" => Some(command::ITEM_HEIGHT_SHRINK),
        "item.grow-height" => Some(command::ITEM_HEIGHT_GROW),
        "row.cycle-height" => Some(command::ROW_HEIGHT_NEXT),
        "focus.left" | "focus.left-arrow" => Some(command::FOCUS_LEFT),
        "focus.right" | "focus.right-arrow" => Some(command::FOCUS_RIGHT),
        "focus.up" | "focus.up-arrow" => Some(command::FOCUS_UP),
        "focus.down" | "focus.down-arrow" => Some(command::FOCUS_DOWN),
        "item.move-left" | "item.move-left-arrow" => Some(command::MOVE_LEFT),
        "item.move-right" | "item.move-right-arrow" => Some(command::MOVE_RIGHT),
        "item.move-up" | "item.move-up-arrow" => Some(command::MOVE_UP),
        "item.move-down" | "item.move-down-arrow" => Some(command::MOVE_DOWN),
        "item.toggle-floating" => Some(command::TOGGLE_FLOATING),
        "item.maximize" => Some(command::TOGGLE_MAXIMISED),
        "item.fullscreen" => Some(command::TOGGLE_FULLSCREEN),
        "item.windowed-fullscreen" => Some(command::TOGGLE_WINDOWED_FULLSCREEN),
        "item.minimize" => Some(command::MINIMISE),
        "item.group-create" => Some(command::TAB_GROUP),
        "item.group-add" => Some(command::TAB_ADD),
        "item.group-next" => Some(command::TAB_NEXT),
        "item.group-previous" => Some(command::TAB_PREVIOUS),
        "item.group-join-left" => Some(command::TAB_JOIN_LEFT),
        "item.group-join-right" => Some(command::TAB_JOIN_RIGHT),
        "item.group-detach" => Some(command::TAB_DETACH),
        "item.group-earlier" => Some(command::TAB_MOVE_EARLIER),
        "item.group-later" => Some(command::TAB_MOVE_LATER),
        "item.group-dissolve" => Some(command::TAB_DISSOLVE),
        "item.scratch-mark" | "item.scratch-unmark" => Some(command::TOGGLE_SCRATCH),
        "item.scratch-show" | "item.scratch-hide" => Some(command::SCRATCH_CALL),
        "focus.recent" => Some(command::SWITCH_RECENT),
        "focus.recent-previous" => Some(command::SWITCH_RECENT_BACK),
        "workspace.next" => Some(command::WORKSPACE_NEXT),
        "workspace.previous" => Some(command::WORKSPACE_PREVIOUS),
        "workspace.back" => Some(command::WORKSPACE_BACK),
        "camera.forward" => Some(command::CAMERA_FORWARD),
        "camera.backward" => Some(command::CAMERA_BACK),
        "camera.left" => Some(command::CAMERA_LEFT),
        "camera.right" => Some(command::CAMERA_RIGHT),
        "camera.down" => Some(command::CAMERA_DOWN),
        "camera.use" => Some(command::CAMERA_USE),
        "camera.jump" => Some(command::CAMERA_JUMP),
        "camera.up" => Some(command::CAMERA_UP),
        "camera.turn-left" => Some(command::CAMERA_TURN_LEFT),
        "camera.turn-right" => Some(command::CAMERA_TURN_RIGHT),
        "camera.look-up" => Some(command::CAMERA_TURN_UP),
        "camera.look-down" => Some(command::CAMERA_TURN_DOWN),
        "camera.roll-left" => Some(command::CAMERA_ROLL_LEFT),
        "camera.roll-right" => Some(command::CAMERA_ROLL_RIGHT),
        _ if id.contains(".monitor-") => {
            let (what, side) = id.split_once(".monitor-")?;
            let block = match what {
                "focus" => command::FOCUS_MONITOR_LEFT,
                "item" => command::ITEM_MONITOR_LEFT,
                "row" => command::COLUMN_MONITOR_LEFT,
                "workspace" => command::WORKSPACE_MONITOR_LEFT,
                _ => return None,
            };
            Some(
                block
                    + ["left", "right", "up", "down"]
                        .iter()
                        .position(|s| *s == side)? as u32,
            )
        }
        _ => id
            .strip_prefix("workspace.select-")
            .and_then(|n| n.parse::<u8>().ok())
            .filter(|n| (1..=9).contains(n))
            .map(|n| command::select_workspace(n - 1))
            .or_else(|| {
                id.strip_prefix("item.move-to-workspace-")
                    .or_else(|| id.strip_prefix("item.workspace-"))
                    .and_then(|n| n.parse::<u8>().ok())
                    .filter(|n| (1..=9).contains(n))
                    .map(|n| command::move_to_workspace(n - 1))
            }),
    }
}

pub fn program_command(index: usize, id: &str, scope: Scope, session: bool) -> Option<u32> {
    if stage_command(id).is_some() || unavailable(id, scope, session).is_some() {
        return None;
    }
    u16::try_from(index)
        .ok()
        .map(lince_wire::screen::command::program)
}

pub fn repeating(
    table: &[CommandDef],
    session: bool,
    custom: &crate::desktop::park_commands::Registry,
) -> Vec<u32> {
    table
        .iter()
        .enumerate()
        .filter(|(_, c)| {
            crate::desktop::Action::of_command(&c.id).is_some_and(crate::desktop::Action::repeats)
                || custom.repeats(&c.id)
        })
        .filter_map(|(index, c)| program_command(index, &c.id, c.scope, session))
        .collect()
}

pub fn global(table: &[CommandDef], session: bool) -> Vec<u32> {
    table
        .iter()
        .enumerate()
        .filter(|(_, c)| {
            c.scope != Scope::Canvas3d
                && !c.id.starts_with("record.")
                && !matches!(&*c.id, "selection.delete" | "edit.undo" | "edit.redo")
        })
        .filter_map(|(index, c)| {
            stage_command(&c.id).or_else(|| program_command(index, &c.id, c.scope, session))
        })
        .collect()
}

pub fn held(id: &str) -> bool {
    stage_command(id).is_some_and(|c| lince_wire::screen::command::camera_bit(c).is_some())
}

pub fn dragged(id: &str) -> bool {
    matches!(
        id,
        "pointer.move" | "pointer.resize" | "record.link" | "record.cut"
    )
}

pub fn path_of(id: &str) -> String {
    format!("/{}", id.replace('.', "/"))
}

pub fn id_of(path: &str) -> Option<&'static str> {
    let id = path.strip_prefix('/')?.replace('/', ".");
    TABLE.iter().find(|t| t.0 == id).map(|t| t.0)
}

pub fn unavailable(id: &str, scope: Scope, session: bool) -> Option<&'static str> {
    if held(id) {
        return Some("Hold its key while the pointer is over the 3D view.");
    }
    if session && (id == "session.logout" || crate::desktop::starts_program(id)) {
        return None;
    }
    if id == "record.link" {
        return Some("Click a selected Record to apply an assertion or drag to a target Record.");
    }
    if id == "record.cut" {
        return Some("Drag across links and review which relationships to remove.");
    }
    if dragged(id) {
        return Some("Hold its modifier and drag an item with its mouse button.");
    }
    if stage_command(id).is_some()
        || matches!(
            id,
            "workspace.move-earlier"
                | "workspace.move-later"
                | "view.spatial"
                | "view.flat"
                | "edit.toggle"
                | "edit.toggle-native"
                | "effect.edit"
                | "item.behavior"
                | "item.save-castle"
        )
    {
        return None;
    }
    if id == "window.properties" {
        return None;
    }
    if id == crate::opening::REAPPLY {
        return None;
    }
    if session && crate::desktop_settings::is_magnification(id) {
        return None;
    }
    Some(match scope {
        Scope::Park => "This command requires a Park session.",
        Scope::Canvas3d => "Switch to the 3D view to use this command.",
        Scope::Interface | Scope::Desktop => "This command is not available in this version yet.",
    })
}

pub type UndoNames = (Option<Arc<str>>, Option<Arc<str>>);

fn shown_name(c: &CommandDef, undo: &UndoNames) -> Arc<str> {
    match (&*c.id, &undo.0, &undo.1) {
        ("edit.undo", Some(what), _) => Arc::from(format!("Undo {what}")),
        ("edit.redo", _, Some(what)) => Arc::from(format!("Redo {what}")),
        _ => c.name.clone(),
    }
}

pub fn rows(
    table: &[CommandDef],
    b: &Bindings,
    undo: &UndoNames,
    session: bool,
) -> Vec<CommandRow> {
    table
        .iter()
        .map(|c| CommandRow {
            path: Arc::from(path_of(&c.id)),
            label: shown_name(c, undo),
            binding: Arc::from(
                b.of(c)
                    .map_or_else(|| "Unbound".to_string(), |ch| ch.physical_text(b.mod_key)),
            ),
            scope: Arc::from(c.scope.label()),
            unavailable: unavailable(&c.id, c.scope, session).map(Arc::from),
        })
        .collect()
}

fn wire_mods(physical: u8) -> u32 {
    [
        (keys::m::SHIFT, 1u32),
        (keys::m::CTRL, 2),
        (keys::m::ALT, 4),
        (keys::m::SUPER, 8),
    ]
    .iter()
    .filter(|(bit, _)| physical & bit != 0)
    .map(|(_, w)| w)
    .sum()
}

fn keysyms_by_name() -> HashMap<Arc<str>, Vec<u32>> {
    let mut by: HashMap<Arc<str>, Vec<u32>> = HashMap::new();
    for keysym in (0x20u32..0x7f)
        .chain(std::iter::once(0xfe20))
        .chain(0xff08..=0xffff)
        .chain(0x1008_ff00..=0x1008_ffff)
    {
        if let Some(c) = keys::chord_of(keysym, 0, ModKey::Super) {
            by.entry(c.key).or_default().push(keysym);
        }
    }
    use lince_wire::{button, screen::command::pointer_key};
    for (name, buttons) in [
        ("MouseLeft", &[button::LEFT][..]),
        ("MouseRight", &[button::RIGHT]),
        ("MouseMiddle", &[button::MIDDLE]),
        ("MouseBack", &[button::SIDE, button::BACK]),
        ("MouseForward", &[button::EXTRA, button::FORWARD]),
    ] {
        by.insert(
            Arc::from(name),
            buttons.iter().map(|&b| pointer_key(b)).collect(),
        );
    }
    by
}

const STAGE_EXTRA: [(&str, u8, &str); 4] = [
    ("view.zoom-in", keys::m::MOD, "Equal"),
    ("edit.redo", keys::m::CTRL, "Y"),
    ("focus.recent", keys::m::SUPER, "Tab"),
    (
        "focus.recent-previous",
        keys::m::SUPER | keys::m::SHIFT,
        "Tab",
    ),
];

pub fn stage_bindings(table: &[CommandDef], b: &Bindings, session: bool) -> Vec<(u32, u32, u32)> {
    let keysyms = keysyms_by_name();
    let of = |key: &str| keysyms.get(key).map(Vec::as_slice).unwrap_or_default();
    let mut out = Vec::new();
    for (index, c) in table.iter().enumerate() {
        let (Some(cmd), Some(ch)) = (
            stage_command(&c.id).or_else(|| program_command(index, &c.id, c.scope, session)),
            b.of(c),
        ) else {
            continue;
        };
        let mods = wire_mods(ch.physical(b.mod_key));
        for &k in of(&ch.key) {
            out.push((mods, k, cmd));
        }
    }
    let named = out.len();
    for (id, mods, key) in STAGE_EXTRA {
        let Some((index, c)) = table.iter().enumerate().find(|(_, c)| &*c.id == id) else {
            continue;
        };
        let Some(cmd) = stage_command(id).or_else(|| program_command(index, id, c.scope, session))
        else {
            continue;
        };
        if c.default.is_none() || b.of(c) != c.default {
            continue;
        }
        let mods = wire_mods(Chord::new(mods, key).physical(b.mod_key));
        for &k in of(key) {
            if !out[..named].iter().any(|o| (o.0, o.1) == (mods, k)) {
                out.push((mods, k, cmd));
            }
        }
    }
    out
}

pub fn rebind(old: &[(u32, u32, u32)], new: &[(u32, u32, u32)]) -> Vec<(u32, u32, Option<u32>)> {
    let mut out: Vec<(u32, u32, Option<u32>)> = old
        .iter()
        .filter(|o| !new.iter().any(|n| (n.0, n.1) == (o.0, o.1)))
        .map(|o| (o.0, o.1, None))
        .collect();
    out.extend(new.iter().map(|n| (n.0, n.1, Some(n.2))));
    out
}

pub fn bindings_path(data: &Path) -> PathBuf {
    data.join("interface.lingua")
}

const TARGET: &str = "interface-config";
const NAMESPACE: &str = "lince.interface";
const LIMIT: usize = 256 << 10;

pub(crate) fn fields(bytes: &[u8]) -> Result<serde_json::Map<String, serde_json::Value>, String> {
    if bytes.len() > LIMIT {
        return Err("Interface configuration exceeds 256 KiB.".into());
    }
    let source = std::str::from_utf8(bytes).map_err(|e| e.to_string())?;
    let ast = lingua::parse(source).map_err(|e| e.to_string())?;
    use lingua::grammar::grammar::Declaration;
    if ast
        .declarations
        .iter()
        .any(|d| !matches!(d, Declaration::Record(_) | Declaration::Extension(_)))
    {
        return Err(
            "Interface configuration accepts Records and Extensions only; scripts are never run."
                .into(),
        );
    }
    let extensions: Vec<_> = ast
        .declarations
        .iter()
        .filter_map(|d| {
            if let Declaration::Extension(e) = d {
                Some(e)
            } else {
                None
            }
        })
        .collect();
    let [extension] = extensions[..] else {
        return Err("Use one @interface-config Record and its lince.interface Extension.".into());
    };
    let projected = lingua::extension::project(extension).map_err(|e| e.to_string())?;
    if projected.target_slug != TARGET || projected.namespace != NAMESPACE {
        return Err("The interface configuration Extension must target @interface-config and lince.interface.".into());
    }
    match projected.fields {
        serde_json::Value::Object(map) => Ok(map),
        _ => Err("The interface configuration's fields are not a document.".into()),
    }
}

pub fn decode(table: &[CommandDef], bytes: &[u8]) -> Result<Bindings, String> {
    let doc = fields(bytes)?;
    let mod_key = match doc.get("mod_key").and_then(serde_json::Value::as_str) {
        None | Some("super") => ModKey::Super,
        Some("alt") => ModKey::Alt,
        Some(other) => return Err(format!("Unknown Mod key: {other}")),
    };
    let mut set = std::collections::BTreeMap::new();
    for b in doc
        .get("bindings")
        .and_then(serde_json::Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
    {
        let id = b
            .get("command")
            .and_then(serde_json::Value::as_str)
            .ok_or("A binding names no command.")?;
        let Some(cmd) = table.iter().find(|c| &*c.id == id) else {
            if crate::desktop::park_commands::custom(id) {
                continue;
            }
            return Err(format!("Unknown command: {id}"));
        };
        if b.get("scope").and_then(serde_json::Value::as_str) != Some(cmd.scope.file()) {
            return Err(format!("{id} has the wrong input scope."));
        }
        let chord = match b.get("chord") {
            None | Some(serde_json::Value::Null) => None,
            Some(serde_json::Value::String(text)) => {
                keys::parse(text).map_err(|e| format!("{id}: {e}"))?
            }
            Some(_) => return Err(format!("{id}: the combination is not text.")),
        };
        if set.insert(cmd.id.clone(), chord).is_some() {
            return Err(format!("{id} is configured more than once."));
        }
    }
    Ok(Bindings { mod_key, set })
}

pub fn read(table: &[CommandDef], path: &Path) -> Result<Bindings, String> {
    match std::fs::read(path) {
        Ok(bytes) => decode(table, &bytes),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Bindings::default()),
        Err(e) => Err(e.to_string()),
    }
}

pub fn encode(
    table: &[CommandDef],
    b: &Bindings,
    previous: Option<&[u8]>,
) -> Result<Vec<u8>, String> {
    let mut doc = previous.and_then(|p| fields(p).ok()).unwrap_or_default();
    let bindings: Vec<serde_json::Value> = b
        .set
        .iter()
        .filter_map(|(id, chord)| {
            let cmd = table.iter().find(|c| c.id == *id)?;
            Some(serde_json::json!({ "command": &**id, "chord": chord.as_ref().map(Chord::text), "scope": cmd.scope.file() }))
        })
        .collect();
    doc.insert("bindings".into(), serde_json::Value::Array(bindings));
    doc.insert(
        "mod_key".into(),
        serde_json::Value::from(match b.mod_key {
            ModKey::Super => "super",
            ModKey::Alt => "alt",
        }),
    );
    let extension = lingua::extension::render(TARGET, NAMESPACE, &serde_json::Value::Object(doc))
        .map_err(|e| e.to_string())?;
    let source = format!("Interface configuration (@interface-config: 0) {{\n}}\n{extension}");
    let canonical = lingua::canonicalize(&source)
        .map_err(|e| e.to_string())?
        .into_bytes();
    decode(table, &canonical)?;
    Ok(canonical)
}

static WRITING: std::sync::Mutex<()> = std::sync::Mutex::new(());

pub(crate) fn update_fields(
    path: &Path,
    edit: impl FnOnce(&mut serde_json::Map<String, serde_json::Value>),
) -> Result<(), String> {
    let _one = WRITING
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut doc = match std::fs::read(path) {
        Ok(bytes) => fields(&bytes)?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => serde_json::Map::new(),
        Err(e) => return Err(e.to_string()),
    };
    edit(&mut doc);
    let extension = lingua::extension::render(TARGET, NAMESPACE, &serde_json::Value::Object(doc))
        .map_err(|e| e.to_string())?;
    let source = format!("Interface configuration (@interface-config: 0) {{\n}}\n{extension}");
    let canonical = lingua::canonicalize(&source)
        .map_err(|e| e.to_string())?
        .into_bytes();
    fields(&canonical)?;
    replace_file(path, &canonical)
}

pub fn write(table: &[CommandDef], path: &Path, b: &Bindings) -> Result<(), String> {
    let _one = WRITING
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let previous = std::fs::read(path).ok();
    let bytes = encode(table, b, previous.as_deref())?;
    replace_file(path, &bytes)
}

fn replace_file(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let dir = path.parent().ok_or("The bindings file has no folder.")?;
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let tmp = path.with_extension("lingua.tmp");
    let written = (|| -> std::io::Result<()> {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        drop(f);
        std::fs::rename(&tmp, path)?;
        std::fs::File::open(dir)?.sync_all()
    })();
    if written.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    written.map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_table_is_the_products() {
        let t = table();
        assert_eq!(t.len(), TABLE.len());
        let ids: std::collections::BTreeSet<&str> = t.iter().map(|c| &*c.id).collect();
        assert_eq!(ids.len(), TABLE.len(), "unique ids");
        let count = |s: Scope| t.iter().filter(|c| c.scope == s).count();
        assert_eq!(
            [
                count(Scope::Interface),
                count(Scope::Canvas3d),
                count(Scope::Desktop),
                count(Scope::Park)
            ],
            [11, 14, 109, 41]
        );
        assert!(
            unavailable("effect.edit", Scope::Interface, false).is_none(),
            "it runs"
        );
        assert!(
            unavailable("session.logout", Scope::Park, false).is_some()
                && unavailable("session.logout", Scope::Park, true).is_none()
        );
        assert!(
            unavailable("session.lock", Scope::Park, false).is_some()
                && unavailable("session.lock", Scope::Park, true).is_none(),
            "a session starts its programs (P-88)"
        );
        assert!(
            unavailable("window.reapply-opening", Scope::Park, true).is_none(),
            "the opening rules are applied again (P-90)"
        );
        let name = |id: &str, undo: &UndoNames| {
            rows(&t, &Bindings::default(), undo, false)
                .into_iter()
                .find(|r| &*r.path == path_of(id))
                .map(|r| r.label.to_string())
        };
        let nothing: UndoNames = (None, None);
        assert_eq!(name("edit.undo", &nothing).as_deref(), Some("Undo"));
        let both: UndoNames = (
            Some(Arc::from("move of 'Kanban'")),
            Some(Arc::from("removal of 3 items")),
        );
        assert_eq!(
            name("edit.undo", &both).as_deref(),
            Some("Undo move of 'Kanban'")
        );
        assert_eq!(
            name("edit.redo", &both).as_deref(),
            Some("Redo removal of 3 items")
        );
        assert_eq!(
            name("edit.toggle", &both).as_deref(),
            Some("Toggle desktop edit mode"),
            "every other command keeps its name"
        );
        assert_eq!(
            stage_command("item.move-to-workspace-1"),
            Some(lince_wire::screen::command::move_to_workspace(0))
        );
        assert_eq!(
            stage_command("item.move-to-workspace-9"),
            Some(lince_wire::screen::command::move_to_workspace(8))
        );
        assert_eq!(stage_command("item.move-to-workspace-10"), None);
        assert_eq!(stage_command("operation.open"), Some(command::OPEN_OPERATION));
        assert_eq!(stage_command("item.close"), Some(command::CLOSE_FOCUSED_WINDOW));
        for n in 1..=9 {
            let legacy = format!("item.workspace-{n}");
            let current = format!("item.move-to-workspace-{n}");
            let wire = command::move_to_workspace(n - 1);
            assert_eq!(stage_command(&legacy), Some(wire));
            let mut off = Bindings::default();
            off.set.insert(current.into(), None);
            assert!(!stage_bindings(&t, &off, false).iter().any(|r| r.2 == wire));
        }
        assert_eq!(stage_command("item.workspace-0"), None);
        assert_eq!(stage_command("item.workspace-10"), None);
        assert_eq!(
            stage_command("view.tiled"),
            Some(lince_wire::screen::command::TILED_VIEW)
        );
        assert_eq!(
            stage_command("focus.left-arrow"),
            stage_command("focus.left")
        );
        assert_eq!(
            stage_command("item.move-up-arrow"),
            Some(lince_wire::screen::command::MOVE_UP)
        );
        assert_eq!(
            stage_command("item.minimize"),
            Some(lince_wire::screen::command::MINIMISE)
        );
        assert_eq!(
            stage_command("edit.undo"),
            Some(lince_wire::screen::command::UNDO)
        );
        use lince_wire::screen::command;
        let shells = [
            command::TAB_NEXT,
            command::TAB_PREVIOUS,
            command::TAB_JOIN_LEFT,
            command::TAB_JOIN_RIGHT,
            command::TAB_DETACH,
            command::TAB_MOVE_EARLIER,
            command::TAB_MOVE_LATER,
            command::TAB_DISSOLVE,
            command::TOGGLE_SCRATCH,
            command::SCRATCH_CALL,
            command::SWITCH_RECENT,
            command::SWITCH_RECENT_BACK,
            command::WORKSPACE_BACK,
            command::UNDO,
            command::REDO,
            command::LAYOUT_FREE,
            command::LAYOUT_COLUMNS,
            command::LAYOUT_ROW,
            command::LAYOUT_COLUMN,
            command::LAYOUT_GRID,
            command::TOGGLE_TILING,
            command::COLUMN_WIDTH_NEXT,
            command::COLUMN_WIDTH_PREVIOUS,
            command::FOCUS_LEFT,
            command::FOCUS_RIGHT,
            command::FOCUS_UP,
            command::FOCUS_DOWN,
            command::MOVE_LEFT,
            command::MOVE_RIGHT,
            command::MOVE_UP,
            command::MOVE_DOWN,
            command::TILED_VIEW,
            command::TOGGLE_FLOATING,
            command::TOGGLE_MAXIMISED,
            command::TOGGLE_FULLSCREEN,
            command::TOGGLE_WINDOWED_FULLSCREEN,
            command::MINIMISE,
            command::ITEM_WIDTH_SHRINK,
            command::ITEM_WIDTH_GROW,
            command::ITEM_HEIGHT_SHRINK,
            command::ITEM_HEIGHT_GROW,
            command::ROW_HEIGHT_NEXT,
            command::PIN_TOGGLE,
            command::BRING_TO_FRONT,
            command::BRING_FORWARD,
            command::SEND_BACKWARD,
            command::SEND_TO_BACK,
            command::FOCUS_TOGGLE,
            command::FOCUS_MONITOR_LEFT,
            command::FOCUS_MONITOR_DOWN,
            command::ITEM_MONITOR_RIGHT,
            command::COLUMN_MONITOR_UP,
            command::WORKSPACE_MONITOR_LEFT,
            command::WORKSPACE_MONITOR_DOWN,
        ];
        let listed = rows(&t, &Bindings::default(), &nothing, false);
        for cmd in shells {
            let c = t
                .iter()
                .find(|c| stage_command(&c.id) == Some(cmd))
                .unwrap_or_else(|| panic!("no row runs {cmd:#x}"));
            let row = listed
                .iter()
                .find(|r| &*r.path == path_of(&c.id))
                .expect("its palette row");
            assert!(
                !row.label.is_empty() && row.unavailable.is_none(),
                "{} runs",
                c.id
            );
        }
        assert_eq!(stage_command("item.group-next"), Some(command::TAB_NEXT));
        assert_eq!(
            stage_command("item.scratch-unmark"),
            stage_command("item.scratch-mark")
        );
        assert_eq!(
            stage_command("item.scratch-hide"),
            Some(command::SCRATCH_CALL)
        );
        assert_eq!(
            stage_command("focus.recent-previous"),
            Some(command::SWITCH_RECENT_BACK)
        );
        assert_eq!(stage_command("item.group-create"), Some(command::TAB_GROUP));
        assert!(
            stage_command("item.group-add") == Some(command::TAB_ADD)
                && unavailable("item.group-add", Scope::Desktop, false).is_none()
        );
        assert!(
            unavailable("view.spatial", Scope::Desktop, false).is_none()
                && unavailable("view.flat", Scope::Desktop, false).is_none(),
            "both run"
        );
        for (c, raw) in t.iter().zip(TABLE.iter()) {
            assert_eq!(
                c.default.is_some(),
                !raw.3.is_empty(),
                "{}'s default reads",
                c.id
            );
            if let Some(d) = &c.default {
                assert_eq!(
                    keys::check(d, c.scope, c.mouse, ModKey::Super),
                    Ok(()),
                    "{}: {}",
                    c.id,
                    d.text()
                );
            }
        }
        assert_eq!(
            t.iter()
                .filter(|c| c.mouse)
                .map(|c| &*c.id)
                .collect::<Vec<_>>(),
            [
                "pointer.move",
                "pointer.resize",
                "record.link",
                "record.cut"
            ]
        );
        assert_eq!(id_of(&path_of("launch.terminal")), Some("launch.terminal"));
        assert_eq!(id_of("/no/such"), None);
    }

    #[test]
    fn record_selection_bindings_work_with_both_mod_keys_and_custom_chords() {
        use lince_wire::{Mods, button, screen::command};
        let table = table();
        for (mod_key, mask) in [(ModKey::Alt, Mods::ALT), (ModKey::Super, Mods::SUPER)] {
            let mut bindings = Bindings {
                mod_key,
                ..Bindings::default()
            };
            let clashes = bindings.conflicts(&table);
            assert!(
                !clashes.iter().flatten().any(|id| id.starts_with("record.")),
                "{clashes:?}"
            );
            let defaults = stage_bindings(&table, &bindings, true);
            assert!(defaults.contains(&(mask, 120, command::RECORD_QUANTITY)));
            assert!(defaults.contains(&(
                mask | Mods::CTRL,
                command::pointer_key(button::LEFT),
                command::RECORD_LINK
            )));
            assert!(defaults.contains(&(
                mask | Mods::SHIFT,
                command::pointer_key(button::LEFT),
                command::RECORD_CUT
            )));
            bindings.set.insert(
                "record.quantity".into(),
                Some(Chord::new(keys::m::MOD | keys::m::CTRL, "X")),
            );
            let custom = stage_bindings(&table, &bindings, true);
            assert!(custom.contains(&(mask | Mods::CTRL, 120, command::RECORD_QUANTITY)));
            assert!(!custom.contains(&(mask, 120, command::RECORD_QUANTITY)));
        }
    }

    #[test]
    fn bindings_are_written_and_read_back() {
        let t = table();
        let dir = tempfile::tempdir().expect("temp dir");
        let path = bindings_path(dir.path());
        assert_eq!(
            read(&t, &path),
            Ok(Bindings::default()),
            "no file: the defaults"
        );
        let mut b = Bindings {
            mod_key: ModKey::Alt,
            ..Bindings::default()
        };
        b.set.insert(
            Arc::from("view.overview"),
            Some(Chord::new(keys::m::MOD | keys::m::SHIFT, "O")),
        );
        b.set.insert(Arc::from("selection.delete"), None);
        write(&t, &path, &b).expect("written");
        assert_eq!(read(&t, &path), Ok(b.clone()));
        let ext = lingua::extension::render(
            TARGET,
            NAMESPACE,
            &serde_json::json!({ "gaps": 12, "bindings": [], "mod_key": "super" }),
        )
        .expect("rendered");
        let previous = lingua::canonicalize(&format!(
            "Interface configuration (@interface-config: 0) {{\n}}\n{ext}"
        ))
        .expect("canonical");
        let saved = encode(&t, &b, Some(previous.as_bytes())).expect("encoded");
        assert_eq!(
            fields(&saved).expect("fields").get("gaps"),
            Some(&serde_json::json!(12)),
            "kept"
        );
        assert_eq!(decode(&t, &saved), Ok(b.clone()));
        let unknown = String::from_utf8(std::fs::read(&path).expect("read"))
            .expect("text")
            .replace("view.overview", "view.nothing");
        assert!(
            decode(&t, unknown.as_bytes()).is_err(),
            "an unknown command refuses the file"
        );
        assert!(decode(&t, b"not lingua at all {").is_err());
    }

    #[test]
    fn open_operation_and_toggle_edit_mode_run_whatever_element_holds_the_keyboard() {
        use lince_wire::screen::command;
        let t = table();
        let g = global(&t, false);
        let own = |id: &str| {
            t.iter()
                .position(|c| &*c.id == id)
                .and_then(|i| program_command(i, id, t[i].scope, false))
        };
        assert!(
            g.contains(&command::OPEN_OPERATION)
                && g.contains(&own("edit.toggle-native").expect("the Program runs it"))
        );
        assert!(g.contains(&command::OPEN_OVERVIEW) && g.contains(&command::SWITCH_RECENT));
        for not in [
            command::DELETE_SELECTION,
            command::UNDO,
            command::REDO,
            command::CAMERA_FORWARD,
        ] {
            assert!(!g.contains(&not), "{not:#x}");
        }
    }

    #[test]
    fn only_shift_moves_the_focused_item_between_monitors_by_default() {
        use lince_wire::screen::command;
        let table = table();
        let mut bindings = Bindings::default();
        let bound = stage_bindings(&table, &bindings, true);
        for (direction, letter) in b"YOIU".iter().enumerate() {
            let key = u32::from(*letter);
            let step = direction as u32;
            assert!(bound.contains(&(8, key, command::FOCUS_MONITOR_LEFT + step)));
            assert!(bound.contains(&(9, key, command::ITEM_MONITOR_LEFT + step)));
            assert!(!bound.iter().any(|&(mods, k, _)| mods == 10 && k == key));
            assert!(
                !bound
                    .iter()
                    .any(|&(_, _, id)| id == command::COLUMN_MONITOR_LEFT + step)
            );
        }
        bindings.set.insert(
            Arc::from("row.monitor-right"),
            Some(Chord::new(keys::m::MOD | keys::m::CTRL, "O")),
        );
        assert!(stage_bindings(&table, &bindings, true).contains(&(
            10,
            0x4f,
            command::COLUMN_MONITOR_RIGHT
        )));
    }

    #[test]
    fn park_zoom_is_global_and_remapping_replaces_the_extra_equals_binding() {
        let t = table();
        use lince_wire::screen::command;
        let (plus, minus) = (command::ZOOM_IN, command::ZOOM_OUT);
        let commands = global(&t, true);
        assert!(commands.contains(&plus) && commands.contains(&minus));
        let mut bindings = Bindings::default();
        let keys = stage_bindings(&t, &bindings, true);
        assert!(keys.contains(&(8, 0x2d, minus)));
        assert!(keys.contains(&(8, 0x3d, plus)));
        assert!(keys.contains(&(9, 0x2b, plus)));
        bindings.set.insert(
            Arc::from("view.zoom-in"),
            Some(Chord::new(keys::m::MOD, "F9")),
        );
        bindings.set.insert(Arc::from("view.zoom-out"), None);
        let keys = stage_bindings(&t, &bindings, true);
        assert!(keys.contains(&(8, 0xffc6, plus)));
        assert!(
            !keys
                .iter()
                .any(|&(_, key, id)| id == minus || (id == plus && matches!(key, 0x3d | 0x2b)))
        );
    }

    #[test]
    fn the_stage_binds_the_chords_of_its_commands() {
        let t = table();
        let d = stage_bindings(&t, &Bindings::default(), false);
        use lince_wire::screen::command;
        let own = |id: &str, session: bool| {
            t.iter()
                .position(|c| &*c.id == id)
                .and_then(|i| program_command(i, id, t[i].scope, session))
        };
        let zoom = command::ZOOM_IN;
        assert!(d.contains(&(8, 0x3d, zoom)));
        assert!(d.contains(&(9, 0x2b, zoom)));
        let mut custom = Bindings::default();
        custom.set.insert(
            Arc::from("view.overview"),
            Some(Chord::new(keys::m::MOD, "Equal")),
        );
        let custom = stage_bindings(&t, &custom, false);
        assert!(custom.contains(&(8, 0x3d, command::OPEN_OVERVIEW)));
        assert!(!custom.contains(&(8, 0x3d, zoom)));
        let toggle = own("edit.toggle", false).expect("the Program runs it");
        assert!(
            d.contains(&(8, 0x65, toggle)) && d.contains(&(8, 0x45, toggle)),
            "Mod+E, e and E"
        );
        assert_eq!(
            command::program_index(toggle).map(|i| &*t[usize::from(i)].id),
            Some("edit.toggle"),
            "the wire's id of its place in the table"
        );
        assert!(
            t.iter()
                .all(|c| stage_command(&c.id)
                    .is_none_or(|cmd| command::program_index(cmd).is_none())),
            "no Stage command is in the Program's range"
        );
        assert_eq!(
            own("view.overview", false),
            None,
            "the Stage's own command keeps its id"
        );
        assert_eq!(
            own("launch.terminal", false),
            None,
            "a command that cannot run is not bound"
        );
        assert!(
            own("launch.terminal", true).is_some(),
            "a session's programs are the Program's commands (P-88)"
        );
        assert_eq!(own("session.logout", false), None);
        let logout = own("session.logout", true).expect("it runs in a session");
        assert!(
            stage_bindings(&t, &Bindings::default(), true).contains(&(9, 0x65, logout)),
            "Mod+Shift+E"
        );
        assert!(!d.iter().any(|b| b.2 == logout), "not outside a session");
        assert!(
            d.contains(&(0, 0xffff, command::DELETE_SELECTION))
                && d.contains(&(0, 0xff9f, command::DELETE_SELECTION))
        );
        assert!(
            d.contains(&(2, 0x6b, command::OPEN_OPERATION))
                && d.contains(&(2, 0x4b, command::OPEN_OPERATION))
        );
        assert!(d.contains(&(9, 0x20, command::OPEN_OVERVIEW)));
        assert!(d.contains(&(8, 0x31, command::select_workspace(0))));
        assert_eq!(
            stage_command("workspace.next"),
            Some(command::WORKSPACE_NEXT)
        );
        assert_eq!(
            stage_command("workspace.previous"),
            Some(command::WORKSPACE_PREVIOUS)
        );
        assert_eq!(
            stage_command("workspace.select-9"),
            Some(command::select_workspace(8))
        );
        assert_eq!(stage_command("workspace.select-0"), None);
        assert!(
            unavailable("workspace.next", Scope::Desktop, false).is_none(),
            "the palette runs it"
        );
        assert!(
            d.contains(&(0, 0x77, command::CAMERA_FORWARD))
                && d.contains(&(0, 0x57, command::CAMERA_FORWARD))
        );
        assert!(
            d.contains(&(0, 0x71, command::CAMERA_DOWN))
                && d.contains(&(0, 0x65, command::CAMERA_UP))
        );
        assert!(
            d.contains(&(0, 0xff51, command::CAMERA_TURN_LEFT))
                && d.contains(&(0, 0xff52, command::CAMERA_TURN_UP))
        );
        assert!(held("camera.forward") && held("camera.look-down") && !held("workspace.next"));
        let key = command::pointer_key;
        assert!(
            d.contains(&(8, key(lince_wire::button::LEFT), command::POINTER_MOVE))
                && d.contains(&(8, key(lince_wire::button::RIGHT), command::POINTER_RESIZE))
        );
        assert!(
            dragged("pointer.move")
                && unavailable("pointer.resize", Scope::Desktop, false)
                    .is_some_and(|why| why.contains("drag"))
        );
        let mut b = Bindings::default();
        b.set.insert(
            Arc::from("pointer.move"),
            Some(Chord::new(keys::m::ALT, "MouseBack")),
        );
        let a = stage_bindings(&t, &b, false);
        assert!(
            a.contains(&(4, key(lince_wire::button::SIDE), command::POINTER_MOVE))
                && a.contains(&(4, key(lince_wire::button::BACK), command::POINTER_MOVE))
        );
        assert!(
            rebind(&d, &a).contains(&(8, key(lince_wire::button::LEFT), None)),
            "the default chord is unbound"
        );
        assert!(unavailable("camera.forward", Scope::Canvas3d, false).is_some());
        let mut b = Bindings {
            mod_key: ModKey::Alt,
            ..Bindings::default()
        };
        assert!(stage_bindings(&t, &b, false).contains(&(4, 0x3d, zoom)));
        b.set.insert(Arc::from("view.zoom-in"), None);
        b.set.insert(Arc::from("selection.delete"), None);
        let a = stage_bindings(&t, &b, false);
        assert!(!a.iter().any(|x| x.2 == zoom));
        assert!(
            a.contains(&(5, 0x20, command::OPEN_OVERVIEW)),
            "Mod is Alt (4) now"
        );
        assert!(
            !a.iter().any(|x| x.2 == command::DELETE_SELECTION),
            "unbound"
        );
        assert!(
            d.contains(&(4, 0xff09, command::SWITCH_RECENT))
                && d.contains(&(5, 0xfe20, command::SWITCH_RECENT_BACK))
        );
        assert!(
            d.contains(&(2, 0x79, command::REDO))
                && d.contains(&(8, 0xff09, command::SWITCH_RECENT))
                && d.contains(&(9, 0xfe20, command::SWITCH_RECENT_BACK))
        );
        let mut b = Bindings::default();
        b.set.insert(Arc::from("edit.redo"), None);
        let a = stage_bindings(&t, &b, false);
        assert!(!a.iter().any(|x| x.2 == command::REDO));
        assert!(
            rebind(&d, &a).contains(&(2, 0x79, None)) && rebind(&d, &a).contains(&(3, 0x5a, None)),
            "Ctrl+Y and Ctrl+Shift+Z are unbound"
        );
        let mut b = Bindings::default();
        b.set.insert(
            Arc::from("focus.recent"),
            Some(Chord::new(keys::m::CTRL, "Tab")),
        );
        let a = stage_bindings(&t, &b, false);
        assert!(
            a.contains(&(2, 0xff09, command::SWITCH_RECENT))
                && !a.contains(&(8, 0xff09, command::SWITCH_RECENT))
                && !a.contains(&(4, 0xff09, command::SWITCH_RECENT))
        );
        let mut b = Bindings::default();
        b.set.insert(
            Arc::from("view.overview"),
            Some(Chord::new(keys::m::CTRL, "Y")),
        );
        let a = stage_bindings(&t, &b, false);
        assert!(
            a.contains(&(2, 0x79, command::OPEN_OVERVIEW))
                && !a.contains(&(2, 0x79, command::REDO))
        );
        assert!(
            a.contains(&(3, 0x5a, command::REDO)),
            "Redo keeps its own combination"
        );
    }
}
