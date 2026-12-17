//! Properties any element can take (design: `05u` #38 — there is no separate class of interface
//! elements; `05m` §10–11, `05ac`, `05d` §6–7): pinned to the screen, filling the usable
//! rectangle or the output, shown always, only in edit mode, on demand or revealed on hover,
//! a stacking layer, a popup anchored to a control.
//!
//! A pinned element is drawn in the screen layer of the output that shows its workspace, in
//! logical px from the output's top-left, and does not scale with the canvas. Its content is
//! ordinary native content (or a program window); these requests only decide its box, its
//! visibility, its stacking and the keys it takes. The scene saves the same properties
//! (`lince_scene`: `Pin`, the `MAXIMISED` and `FULLSCREEN` flags, visibility, layer).

/// Where an element pinned to the screen sits (`ShellRequest::Pin`; the scene's `Pin`): the point
/// at fraction `anchor` of its own box is at fraction `anchor` of the usable rectangle, plus
/// `offset` logical px; its box is its natural size times `scale`. Anchor `[0, 1]` with offset
/// `[16, -64]` keeps its bottom-left corner 16 px from the left and 64 px above the bottom on any
/// screen; `[0.5, 0.5]` with no offset keeps it centred.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScreenPin {
    pub anchor: [f32; 2],
    pub offset: [f32; 2],
    pub scale: f32,
}

impl ScreenPin {
    /// Pinned at the top-left corner of the usable rectangle plus `offset`, unscaled.
    pub fn at(offset: [f32; 2]) -> ScreenPin {
        ScreenPin {
            anchor: [0.0, 0.0],
            offset,
            scale: 1.0,
        }
    }

    /// Anchor in `[0, 1]`, offset finite, scale finite and positive (the scene's validation).
    pub fn is_valid(&self) -> bool {
        self.anchor.iter().all(|a| (0.0..=1.0).contains(a))
            && self.offset.iter().all(|o| o.is_finite())
            && self.scale.is_finite()
            && self.scale > 0.0
    }

    /// The box (x, y, w, h, logical px) of an element of natural `size` pinned in `area`.
    pub fn place(&self, size: [f32; 2], area: [f32; 4]) -> [f32; 4] {
        let (w, h) = (size[0] * self.scale, size[1] * self.scale);
        let x = area[0] + self.anchor[0] * (area[2] - w) + self.offset[0];
        let y = area[1] + self.anchor[1] * (area[3] - h) + self.offset[1];
        [x, y, w, h]
    }

    /// The pin with the same anchor and scale that puts a box at `top_left` in `area`: what a
    /// drag of a pinned element saves.
    pub fn moved_to(&self, top_left: [f32; 2], size: [f32; 2], area: [f32; 4]) -> ScreenPin {
        let (w, h) = (size[0] * self.scale, size[1] * self.scale);
        let offset = [
            top_left[0] - area[0] - self.anchor[0] * (area[2] - w),
            top_left[1] - area[1] - self.anchor[1] * (area[3] - h),
        ];
        ScreenPin { offset, ..*self }
    }
}

/// The rectangle a filling element keeps (`ShellRequest::Fill`, `ShellRequest::Cover`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CoverRect {
    /// The output's usable rectangle: below the bars; the edit panel does not shrink it.
    Usable,
    /// The whole output (Overview, dialogs, the tutorial).
    Output,
}

/// When an element is shown (`ShellRequest::Visible`; revealed on hover is
/// `ShellRequest::Reveal`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Visible {
    Always,
    /// Exactly while edit mode is on, flipped in the same frame as the mode.
    EditMode,
    /// On demand, shown or hidden by request; whether it is shown is runtime state, not saved.
    Shown(bool),
}

/// Which side of its control a popup prefers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PopupSide {
    Below,
    Above,
    /// Below, centred on the control (the item action bar under its subject).
    BelowCentred,
    /// Above, centred on the control (the item action bar over its subject, as the old one).
    AboveCentred,
}

/// A camera action on an output's canvas (`ShellRequest::Camera`: the canvas corner controls,
/// `05ac` §9, parity CC14–CC21), set at once — not with the focus slide's spring.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CameraOp {
    /// The camera's centre to the canvas origin; the zoom and the elements stay (CC15).
    Recenter,
    /// The zoom multiplied by this factor (1.2 in, 1 / 1.2 out), keeping the view's centre,
    /// between 0.0001 and 3 (CC16).
    Zoom(f64),
    /// The zoom set to this value, keeping the centre (a lesson's 80 %).
    ZoomTo(f64),
    /// The zoom to 1, keeping the centre (CC17).
    ResetZoom,
    /// Every element of the canvas's workspace — not an owner's cards, nothing without a size —
    /// placed around the view's centre on a square grid spaced at the largest side plus 24 px,
    /// the slots nearest the centre first, in the order the elements were made, the arrangement
    /// centred (CC19–CC21). The camera does not move; the moves are one undo step.
    BringHere,
    /// The camera centred on the world rectangle `rect` (x, y, width, height, units), zoomed so
    /// that it fits the view less `margin` logical px on each side, at most `max_zoom` (a new
    /// workspace opened onto what it holds: the Showoff).
    Frame {
        rect: [f64; 4],
        margin: f64,
        max_zoom: f64,
    },
}

/// Default stacking values (`05m` §10): an element of a higher layer is drawn above and hit
/// before every element of a lower one; inside a layer the saved order decides. Canvas elements
/// default to 0; these are the defaults of the elements a new workspace pins to the screen.
pub mod layer {
    pub const CORNER: u8 = 5;
    pub const PANEL: u8 = 7;
    pub const MENU: u8 = 8;
    pub const TOOLTIP: u8 = 9;
    pub const TUTORIAL: u8 = 10;
    /// The interface's file picker while its session is open, above everything but the call UI
    /// (stage DS-42).
    pub const PICKER: u8 = 11;
    /// The call UI. The picker's and the call UI's layers are the Stage's to give: a layer Content
    /// asks for stops at [`TUTORIAL`] (stage DS-42).
    pub const CALL: u8 = 12;
}

/// Command ids shared by Chrome, Content and the Stage (`UiEvent::Command::command`).
pub mod command {
    /// Open the Operation palette.
    pub const OPEN_OPERATION: u32 = 0x0001_0001;
    /// Delete the selection; the items come in `UiEvent::DeleteRequest`.
    pub const DELETE_SELECTION: u32 = 0x0001_0002;
    pub const OPEN_OVERVIEW: u32 = 0x0001_0003;
    /// The tutorial lets go of the input it held.
    pub const TUTORIAL_RELEASE: u32 = 0x0001_0004;
    /// Group the selection (`05al` §1, §7): at least two elements, all in one workspace, none
    /// pinned to the screen; groups it touches merge into the new one. A refusal comes back as
    /// `UiEvent::CommandRefused` naming the rule that failed (stage DS-50).
    pub const GROUP: u32 = 0x0001_0005;
    /// Dissolve every group the selection touches.
    pub const UNGROUP: u32 = 0x0001_0006;
    /// Take the first selected grouped element out of its group and select it alone; a group left
    /// with one member ends.
    pub const DETACH: u32 = 0x0001_0007;
    /// Show the next workspace of the user's order (`Stage::set_workspace_order`) on the canvas of
    /// the output with the pointer; at the last one, nothing (`05d` §10: "down is the next"; stage
    /// DS-54).
    pub const WORKSPACE_NEXT: u32 = 0x0001_0008;
    /// Show the previous workspace of the user's order; at the first one, nothing.
    pub const WORKSPACE_PREVIOUS: u32 = 0x0001_0009;
    /// Close Overview (Content's command, as `OPEN_OVERVIEW` opens it): four fingers up on the
    /// touchpad (`05d` §10).
    pub const CLOSE_OVERVIEW: u32 = 0x0001_000A;
    /// Show the workspace the output with the pointer showed before the one it shows now: each
    /// output keeps its own history (`05m` §2), so two of these go back and forth (stage DS-70).
    pub const WORKSPACE_BACK: u32 = 0x0001_000B;
    /// The move a drag onto a live preview asked for (`ShellRequest::PreviewDrag`): never bound;
    /// the Program's refusal of it comes back as `UiEvent::CommandRefused` under it, so the element
    /// the drag started in can say so (Overview's notice, OV30; stage DS-81).
    pub const PREVIEW_MOVE: u32 = 0x0001_000C;
    /// Undo the newest change to the scene and its placements (`01`: undo is per feature — a
    /// focused element with an undo of its own, a text field, keeps `Ctrl+Z`; Content forwards an
    /// unhandled one here). The Stage ends a move or resize in progress first, so its batch is
    /// saved before, and queues the request for the Program (`Stage::take_undo_requests`), which
    /// asks the journal and replays what it undid (stage DS-84). `Ctrl+Z` by default.
    pub const UNDO: u32 = 0x0001_000D;
    /// Redo the newest undone change (`Ctrl+Shift+Z` and `Ctrl+Y` by default); any new change
    /// clears what can be redone.
    pub const REDO: u32 = 0x0001_000E;
    /// Ask to close only the program window with the keyboard. This never
    /// removes a native item or applies to the current selection.
    pub const CLOSE_FOCUSED_WINDOW: u32 = 0x0001_000F;
    /// The arrangement of the workspace the output with the pointer shows (`01` "Layouts", `05m`
    /// §3; stage DS-85): Free (authored positions: turning tiling off puts every element back
    /// where and as large as it was, with the camera it had), scrolling columns, one row, one
    /// column, a grid. One undo step each.
    pub const LAYOUT_FREE: u32 = 0x0001_0400;
    pub const LAYOUT_COLUMNS: u32 = 0x0001_0401;
    pub const LAYOUT_ROW: u32 = 0x0001_0402;
    pub const LAYOUT_COLUMN: u32 = 0x0001_0403;
    pub const LAYOUT_GRID: u32 = 0x0001_0404;
    /// Free ↔ the tiled layout used last (scrolling columns at first).
    pub const TOGGLE_TILING: u32 = 0x0001_0405;
    /// The focused element's column takes the next (previous) width of the workspace's presets
    /// (a third, a half, two thirds, full by default), round the list.
    pub const COLUMN_WIDTH_NEXT: u32 = 0x0001_0406;
    pub const COLUMN_WIDTH_PREVIOUS: u32 = 0x0001_0407;
    /// Directional focus (`05m` §4): the neighbouring column or tile when tiled, the nearest
    /// element in that direction on a free canvas; the camera follows.
    pub const FOCUS_LEFT: u32 = 0x0001_0408;
    pub const FOCUS_RIGHT: u32 = 0x0001_0409;
    pub const FOCUS_UP: u32 = 0x0001_040A;
    pub const FOCUS_DOWN: u32 = 0x0001_040B;
    /// Directional move of the focused element: its column trades places with the neighbouring
    /// one (left, right), its tile with the neighbouring tile (up, down); in a row, a column or a
    /// grid, with its neighbour in their order.
    pub const MOVE_LEFT: u32 = 0x0001_040C;
    pub const MOVE_RIGHT: u32 = 0x0001_040D;
    pub const MOVE_UP: u32 = 0x0001_040E;
    pub const MOVE_DOWN: u32 = 0x0001_040F;
    /// The Tiled view: the tiled workspace shown at half zoom, and back.
    pub const TILED_VIEW: u32 = 0x0001_0410;
    /// Per-item states of the element or window with the keyboard (else the one selected), saved
    /// as its placement flags (stage DS-86): floating keeps its own geometry above the tiles;
    /// maximised fills the work rectangle (tiled in columns: its column takes the whole width);
    /// fullscreen fills the output; windowed fullscreen keeps its box and tells the program it is
    /// fullscreen; minimised hides it.
    pub const TOGGLE_FLOATING: u32 = 0x0001_0411;
    pub const TOGGLE_MAXIMISED: u32 = 0x0001_0412;
    pub const TOGGLE_FULLSCREEN: u32 = 0x0001_0413;
    pub const TOGGLE_WINDOWED_FULLSCREEN: u32 = 0x0001_0414;
    pub const MINIMISE: u32 = 0x0001_0415;
    /// Compact groups (`01` "Layouts", `05m` §3; stage DS-87): several members share one tile, one
    /// shown — the others wait hidden — as tabs. Each acts on the tile of the element or window
    /// with the keyboard, in a tiled workspace, and is one undo step. The next (previous) member
    /// of the tile is shown and takes the keyboard, round the tile.
    pub const TAB_NEXT: u32 = 0x0001_0416;
    pub const TAB_PREVIOUS: u32 = 0x0001_0417;
    /// The focused member joins the tile left (right) of its own as its shown member: in scrolling
    /// columns the tile at its height in the neighbouring column, else the neighbour in the order.
    pub const TAB_JOIN_LEFT: u32 = 0x0001_0418;
    pub const TAB_JOIN_RIGHT: u32 = 0x0001_0419;
    /// The focused member leaves its compact group for a column of its own after it.
    pub const TAB_DETACH: u32 = 0x0001_041A;
    /// The focused member moves one place earlier (later) among its tile's members.
    pub const TAB_MOVE_EARLIER: u32 = 0x0001_041B;
    pub const TAB_MOVE_LATER: u32 = 0x0001_041C;
    /// The focused member's compact group ends: each member takes a column of its own, in order.
    pub const TAB_DISSOLVE: u32 = 0x0001_041D;
    /// Scratch items (`05m` §3: "parked off to the side until called"; stage DS-88). The element
    /// or window with the keyboard (else the one selected) becomes a scratch item and is parked —
    /// hidden, out of the tiles — or, when it is one, stops being one. Saved as its placement
    /// flags.
    pub const TOGGLE_SCRATCH: u32 = 0x0001_041E;
    /// Calls the scratch item parked longest ago: shown above everything on the canvas of the
    /// output with the pointer, centred in its work rectangle (an element pinned to the screen:
    /// where its pin puts it), with the keyboard. While a called scratch item has the keyboard,
    /// parks it instead and gives the keyboard back. Nothing is saved.
    pub const SCRATCH_CALL: u32 = 0x0001_041F;
    /// The most-recently-used switcher (`01` "Layouts"; stage DS-89): the elements and windows of
    /// every canvas workspace, the one used last first. Run by a chord with `Ctrl`, `Alt` or the
    /// logo key held, it opens a session — `UiEvent::Switcher` — that each further command steps
    /// (`SWITCH_RECENT` to the next older one, `SWITCH_RECENT_BACK` back; the arrow keys too) and
    /// that ends when those modifiers are released, or at `Return` or `space`, by showing the
    /// chosen one and giving it the keyboard (`ShellRequest::Activate`'s act); `Escape` ends it
    /// with nothing changed. Run with no such modifier held (a button), it switches at once.
    pub const SWITCH_RECENT: u32 = 0x0001_0420;
    pub const SWITCH_RECENT_BACK: u32 = 0x0001_0421;
    /// Held pointer commands (`01` "Layouts": Mod + left drag moves, Mod + right drag resizes; stage
    /// DS-110): bound to a pointer chord — `Stage::set_binding` with [`pointer_key`] of a mouse
    /// button as the chord's key, `Super` + left and `Super` + right by default — a press of that
    /// button with those modifiers over an element or a program's window moves it, or resizes it
    /// from the nearest edge or corner, whatever lies under the pointer, until the release;
    /// `Escape` puts it back. Never run once: from a palette they do nothing.
    pub const POINTER_MOVE: u32 = 0x0001_0500;
    pub const POINTER_RESIZE: u32 = 0x0001_0501;
    /// Size steps for the element or window with the keyboard, else the one selected (`01`
    /// "Layouts"; stage DS-111), one step — 64 px until `Stage::set_resize_step` — narrower, wider,
    /// shorter or taller: a tiled member's column or tile in scrolling columns, else the element's
    /// own box with its top-left corner staying put. One undo step; a refusal comes back as
    /// `UiEvent::CommandRefused`.
    pub const ITEM_WIDTH_SHRINK: u32 = 0x0001_0510;
    pub const ITEM_WIDTH_GROW: u32 = 0x0001_0511;
    pub const ITEM_HEIGHT_SHRINK: u32 = 0x0001_0512;
    pub const ITEM_HEIGHT_GROW: u32 = 0x0001_0513;
    /// The focused tile takes the next height of the workspace's presets (the column widths' list
    /// read against the work height), round the list; it needs a column of several tiles.
    pub const ROW_HEIGHT_NEXT: u32 = 0x0001_0514;
    /// The selection — with nothing selected, the element or window with the keyboard — is pinned
    /// to the screen where and as large as it shows, or, when all of it is pinned already, goes
    /// back to the canvas at the point under it (`01` "Pin to screen" / "Unpin"; stage DS-112). One
    /// undo step; a refusal comes back as `UiEvent::CommandRefused`.
    pub const PIN_TOGGLE: u32 = 0x0001_0520;
    /// The same elements raised or lowered inside their layer of their workspace's stacking order,
    /// keeping their own order: to the top, one place up, one place down, to the bottom.
    pub const BRING_TO_FRONT: u32 = 0x0001_0521;
    pub const BRING_FORWARD: u32 = 0x0001_0522;
    pub const SEND_BACKWARD: u32 = 0x0001_0523;
    pub const SEND_TO_BACK: u32 = 0x0001_0524;
    /// Focus / Unfocus (`01` "Focus"; stage DS-113): with the keyboard on something, it is given
    /// up and the camera stops following; with it on nothing, an element or window of the
    /// workspace the pointer's output shows takes it, the camera following — the first selected
    /// one, else the one of that workspace that had the keyboard last, else the one nearest the
    /// middle of the view.
    pub const FOCUS_TOGGLE: u32 = 0x0001_0530;
    /// The monitor commands (`01` "Monitors"; stage DS-114), in blocks of four — left, right, up,
    /// down — towards the output on that side of the one with the pointer. Focus: the pointer
    /// (when the host owns it) and the keyboard go there, the keyboard to what had it last in the
    /// workspace shown there. Item: the selection, or the element or window with the keyboard,
    /// moves to the workspace that output shows, as `MOVE_TO_WORKSPACE` moves it. Column: every
    /// member of its column, in scrolling columns. Workspace: the two outputs trade the workspaces
    /// they show. With no output on that side, a refusal says so.
    pub const FOCUS_MONITOR_LEFT: u32 = 0x0001_0540;
    pub const FOCUS_MONITOR_RIGHT: u32 = 0x0001_0541;
    pub const FOCUS_MONITOR_UP: u32 = 0x0001_0542;
    pub const FOCUS_MONITOR_DOWN: u32 = 0x0001_0543;
    pub const ITEM_MONITOR_LEFT: u32 = 0x0001_0544;
    pub const ITEM_MONITOR_RIGHT: u32 = 0x0001_0545;
    pub const ITEM_MONITOR_UP: u32 = 0x0001_0546;
    pub const ITEM_MONITOR_DOWN: u32 = 0x0001_0547;
    pub const COLUMN_MONITOR_LEFT: u32 = 0x0001_0548;
    pub const COLUMN_MONITOR_RIGHT: u32 = 0x0001_0549;
    pub const COLUMN_MONITOR_UP: u32 = 0x0001_054A;
    pub const COLUMN_MONITOR_DOWN: u32 = 0x0001_054B;
    pub const WORKSPACE_MONITOR_LEFT: u32 = 0x0001_054C;
    pub const WORKSPACE_MONITOR_RIGHT: u32 = 0x0001_054D;
    pub const WORKSPACE_MONITOR_UP: u32 = 0x0001_054E;
    pub const WORKSPACE_MONITOR_DOWN: u32 = 0x0001_054F;
    /// Compact groups from chosen items (`01` "Create a compact group", "Add items to this
    /// compact group"; stage DS-115): the selected tiled members of the workspace the pointer's
    /// output shows join the tile of the element or window with the keyboard (else of the first
    /// selected) as its members. `TAB_GROUP` starts a group from a tile with one member;
    /// `TAB_ADD` adds to a tile that is a group already. One undo step; a refusal comes back as
    /// `UiEvent::CommandRefused`.
    pub const TAB_GROUP: u32 = 0x0001_0550;
    pub const TAB_ADD: u32 = 0x0001_0551;
    /// Item controls' placement flags (the old "World pin" and "Follow slope") for the first
    /// selected element — with nothing selected, the element with the keyboard: fixed in the world
    /// or not (`PlacementFlags::WORLD_PINNED`), resting on the terrain in 3D or not
    /// (`FOLLOW_SLOPE`). One undo step each; with nothing to act on, `UiEvent::CommandRefused`.
    pub const WORLD_PIN_TOGGLE: u32 = 0x0001_0560;
    pub const FOLLOW_SLOPE_TOGGLE: u32 = 0x0001_0561;
    /// The selection with its groups made whole keeps its date events inside it, or lets them
    /// leave (the old item bar's last button; `PlacementFlags::EVENT_BOUNDARY` on every member:
    /// set on all when none has it, else cleared on all). One undo step.
    pub const EVENT_BOUNDARY_TOGGLE: u32 = 0x0001_0562;
    /// The old Item controls' "Bind Area to camera" and "Detach Area binding", for the first
    /// selected element (with nothing selected, the element with the keyboard), which must be a
    /// drawn Area: bound (`PlacementFlags::CAMERA_BOUND`), it keeps its place relative to the
    /// camera of the view that shows its workspace — the view's centre plus the offset it had
    /// when bound, in world units — and its forces still act on the canvas items in its reach;
    /// detached, it stays where it is. One undo step each; anything else, or nothing, is refused
    /// with `UiEvent::CommandRefused`.
    pub const CAMERA_BIND: u32 = 0x0001_0563;
    pub const CAMERA_UNBIND: u32 = 0x0001_0564;
    /// The first chord key that is a mouse button and no keysym (XKB's end at `0x1fff_ffff`).
    pub const POINTER_KEY: u32 = 0x2000_0000;

    /// The chord key of mouse button `button` (an evdev code, `lince_wire::button`): what
    /// `Stage::set_binding` takes in the keysym's place to bind a pointer chord.
    pub const fn pointer_key(button: u32) -> u32 {
        POINTER_KEY | (button & 0xffff)
    }

    /// `SELECT_WORKSPACE + k` shows the workspace at position `k` (from 0, below 256) of the user's
    /// order ("Select workspace k + 1", `Mod+1`…`Mod+9`); past the end, nothing.
    pub const SELECT_WORKSPACE: u32 = 0x0001_0100;

    /// The command that shows the workspace at position `k` of the user's order.
    pub const fn select_workspace(k: u8) -> u32 {
        SELECT_WORKSPACE + k as u32
    }

    /// `MOVE_TO_WORKSPACE + k` moves the selection — or, with nothing selected, the element or
    /// window with the keyboard — to the workspace at position `k` (from 0, below 256) of the
    /// user's order ("Move item to workspace k + 1", `Mod+Shift+1`…`Mod+Shift+9` in the Program's
    /// table). The Program checks what may move (`Scene::can_move`) and saves it; a refusal comes
    /// back as `UiEvent::CommandRefused` naming the rule (stage DS-78).
    pub const MOVE_TO_WORKSPACE: u32 = 0x0001_0300;

    /// The command that moves the selection to the workspace at position `k` of the user's order.
    pub const fn move_to_workspace(k: u8) -> u32 {
        MOVE_TO_WORKSPACE + k as u32
    }

    /// Held commands for the 3D camera of the canvas under the pointer (`05g` §15; stage DS-68,
    /// DS-75): the Stage's binding table takes a key bound to one while no text field and no
    /// program window has the keyboard (an element with no field focused, a card `Tab` reached,
    /// lets it through) and the pointer's output shows a canvas in 3D, held from its press to its
    /// release; the camera's controller reads them at each frame (`Stage::take_camera_input`). Fly
    /// forward, back, left, right, down and up (`W` `S` `A` `D` `Q` `E` by default), and turn (the
    /// arrows).
    pub const CAMERA_FORWARD: u32 = 0x0001_0200;
    pub const CAMERA_BACK: u32 = 0x0001_0201;
    pub const CAMERA_LEFT: u32 = 0x0001_0202;
    pub const CAMERA_RIGHT: u32 = 0x0001_0203;
    pub const CAMERA_DOWN: u32 = 0x0001_0204;
    pub const CAMERA_UP: u32 = 0x0001_0205;
    pub const CAMERA_TURN_LEFT: u32 = 0x0001_0206;
    pub const CAMERA_TURN_RIGHT: u32 = 0x0001_0207;
    pub const CAMERA_TURN_UP: u32 = 0x0001_0208;
    pub const CAMERA_TURN_DOWN: u32 = 0x0001_0209;
    pub const CAMERA_ROLL_LEFT: u32 = 0x0001_020a;
    pub const CAMERA_ROLL_RIGHT: u32 = 0x0001_020b;

    /// The bit of a held camera command in `CameraInput::held` (`1 << (cmd − CAMERA_FORWARD)`),
    /// `None` for any other command.
    pub const fn camera_bit(cmd: u32) -> Option<u16> {
        if cmd >= CAMERA_FORWARD && cmd <= CAMERA_ROLL_RIGHT {
            Some(1 << (cmd - CAMERA_FORWARD))
        } else {
            None
        }
    }

    /// The Program's own commands: `PROGRAM + k` is entry `k` of the Program's command table, for
    /// a command the Program runs itself and the Stage does not — zoom, the edit mode's toggles,
    /// the 3D and flat views, an effect's editor, the session's end. The Stage runs none of
    /// them: a chord bound to one (`Stage::set_binding`) is delivered to Content as
    /// `UiEvent::Command`, in input order (stage DS-56), where the Program runs it as its palette
    /// does. No shared command is numbered in `PROGRAM..PROGRAM_END`, and none ever will be.
    pub const PROGRAM: u32 = 0x0002_0000;
    /// One past the last id of the Program's range: its table holds at most 65,536 commands.
    pub const PROGRAM_END: u32 = 0x0003_0000;

    /// The Program's command of entry `index` of its table.
    pub const fn program(index: u16) -> u32 {
        PROGRAM + index as u32
    }

    /// The entry of the Program's table a command names; `None` for a command outside its range.
    pub const fn program_index(cmd: u32) -> Option<u16> {
        if cmd >= PROGRAM && cmd < PROGRAM_END {
            Some((cmd - PROGRAM) as u16)
        } else {
            None
        }
    }
}

/// The colour of the tutorial's dim around its cut-out (`ShellRequest::Highlight`): black at 55 %,
/// premultiplied (bytes R, G, B, A from the least significant).
pub const HIGHLIGHT_DIM: u32 = 0x8C00_0000;

/// Gap between a control and its tooltip, logical px.
pub const TOOLTIP_GAP: f32 = 8.0;
/// How far inside the output a tooltip stays, logical px.
pub const TOOLTIP_INSET: f32 = 4.0;
/// How long a tooltip that is not anchored to its control stays, ns (parity TT12).
pub const TOOLTIP_NS: u64 = 10_000_000_000;

/// Where a tooltip of `size` goes for a control whose box on screen is `control`, inside `area`
/// (TT17–TT18): centred on the control, [`TOOLTIP_GAP`] above it; when that would come within
/// [`TOOLTIP_INSET`] of the top, the gap below it instead — except an anchored tooltip, which
/// stays above; kept the inset inside the left and right edges. Chrome's `place_tooltip`,
/// mirrored: the Stage applies it while the control moves.
pub fn place_tooltip(
    control: [f32; 4],
    size: [f32; 2],
    area: [f32; 4],
    anchored: bool,
) -> [f32; 4] {
    let [cx, cy, cw, ch] = control;
    let (left, right) = (area[0] + TOOLTIP_INSET, area[0] + area[2] - TOOLTIP_INSET);
    let (top, bottom) = (area[1] + TOOLTIP_INSET, area[1] + area[3] - TOOLTIP_INSET);
    let w = size[0].min(right - left).max(0.0);
    let x = (cx + cw * 0.5 - w * 0.5).clamp(left, (right - w).max(left));
    let above = cy - TOOLTIP_GAP - size[1];
    let y = if above >= top || anchored {
        above.max(top)
    } else {
        (cy + ch + TOOLTIP_GAP).min((bottom - size[1]).max(top))
    };
    [x, y, w, size[1]]
}

/// Gap between a control and its popup, logical px.
pub const POPUP_GAP: f32 = 4.0;
/// How far inside the output a popup stays, logical px.
pub const POPUP_MARGIN: f32 = 8.0;

/// Where a popup of `size` goes for a control whose box on screen is `anchor` (x, y, w, h),
/// inside `area` (the output): on the preferred side with a gap of [`POPUP_GAP`]; on the other
/// side when there is no room and the other side has more; shifted to stay [`POPUP_MARGIN`]
/// inside; never taller or wider than the room (its content then scrolls). Its left edge is the
/// control's, or, for a centred side, its centre the control's centre. Chrome's
/// `overlay::place_popup`, mirrored: the Stage applies it while the control moves.
pub fn place_popup(anchor: [f32; 4], size: [f32; 2], area: [f32; 4], side: PopupSide) -> [f32; 4] {
    let [ax, ay, aw, ah] = anchor;
    let (top, bottom) = (area[1] + POPUP_MARGIN, area[1] + area[3] - POPUP_MARGIN);
    let (left, right) = (area[0] + POPUP_MARGIN, area[0] + area[2] - POPUP_MARGIN);
    let below = (bottom - (ay + ah + POPUP_GAP)).max(0.0);
    let above = ((ay - POPUP_GAP) - top).max(0.0);
    let go_below = match side {
        PopupSide::Below | PopupSide::BelowCentred => size[1] <= below || below >= above,
        PopupSide::Above | PopupSide::AboveCentred => !(size[1] <= above || above >= below),
    };
    let room = if go_below { below } else { above };
    let h = size[1].min(room.max(0.0)).min(bottom - top).max(0.0);
    let y = if go_below {
        ay + ah + POPUP_GAP
    } else {
        ay - POPUP_GAP - h
    };
    let w = size[0].max(aw.min(right - left)).min(right - left).max(0.0);
    let x = if matches!(side, PopupSide::BelowCentred | PopupSide::AboveCentred) {
        ax + (aw - w) * 0.5
    } else {
        ax
    };
    let x = x.clamp(left, (right - w).max(left));
    [x, y.clamp(top, (bottom - h).max(top)), w, h]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pin_keeps_its_corner_whatever_the_screen() {
        let small = [0.0, 40.0, 360.0, 600.0];
        let big = [0.0, 40.0, 1920.0, 1040.0];
        let corner = ScreenPin {
            anchor: [0.0, 1.0],
            offset: [16.0, -64.0],
            scale: 1.0,
        };
        assert_eq!(
            corner.place([200.0, 40.0], small),
            [16.0, 40.0 + 600.0 - 40.0 - 64.0, 200.0, 40.0]
        );
        assert_eq!(
            corner.place([200.0, 40.0], big),
            [16.0, 40.0 + 1040.0 - 40.0 - 64.0, 200.0, 40.0]
        );
        let centred = ScreenPin {
            anchor: [0.5, 0.5],
            offset: [0.0, 0.0],
            scale: 2.0,
        };
        assert_eq!(
            centred.place([100.0, 50.0], [0.0, 0.0, 800.0, 600.0]),
            [300.0, 250.0, 200.0, 100.0]
        );
        let moved = corner.moved_to([30.0, 400.0], [200.0, 40.0], big);
        assert_eq!(moved.place([200.0, 40.0], big)[..2], [30.0, 400.0]);
        assert_eq!(moved.anchor, corner.anchor);
        assert!(
            corner.is_valid()
                && !ScreenPin {
                    anchor: [1.5, 0.0],
                    ..corner
                }
                .is_valid()
                && !ScreenPin {
                    scale: 0.0,
                    ..corner
                }
                .is_valid()
        );
    }

    /// Chrome's own tooltip cases, so the two copies stay one rule.
    #[test]
    fn a_tooltip_is_centred_above_its_control_and_flips_below_near_the_top() {
        let out = [0.0, 0.0, 800.0, 600.0];
        assert_eq!(
            place_tooltip([100.0, 300.0, 40.0, 40.0], [100.0, 30.0], out, false),
            [70.0, 262.0, 100.0, 30.0]
        );
        assert_eq!(
            place_tooltip([100.0, 10.0, 40.0, 40.0], [100.0, 30.0], out, false),
            [70.0, 58.0, 100.0, 30.0]
        );
        assert_eq!(
            place_tooltip([100.0, 10.0, 40.0, 40.0], [100.0, 30.0], out, true)[1],
            4.0
        );
        assert_eq!(
            place_tooltip([0.0, 300.0, 20.0, 20.0], [100.0, 30.0], out, false)[0],
            4.0
        );
    }

    /// Chrome's own cases, so the two copies stay one rule.
    #[test]
    fn a_popup_goes_below_its_control_and_flips_when_there_is_no_room() {
        let out = [0.0, 0.0, 800.0, 600.0];
        assert_eq!(
            place_popup(
                [100.0, 100.0, 200.0, 30.0],
                [160.0, 120.0],
                out,
                PopupSide::Below
            ),
            [100.0, 134.0, 200.0, 120.0]
        );
        assert_eq!(
            place_popup(
                [100.0, 520.0, 200.0, 30.0],
                [200.0, 120.0],
                out,
                PopupSide::Below
            ),
            [100.0, 396.0, 200.0, 120.0]
        );
        let r = place_popup(
            [700.0, 100.0, 90.0, 30.0],
            [300.0, 100.0],
            out,
            PopupSide::Below,
        );
        assert_eq!(r[0] + r[2], 792.0);
        let r = place_popup(
            [100.0, 280.0, 100.0, 30.0],
            [100.0, 900.0],
            out,
            PopupSide::Below,
        );
        assert_eq!(r, [100.0, 314.0, 100.0, 278.0]);
        assert_eq!(
            place_popup(
                [100.0, 300.0, 200.0, 30.0],
                [200.0, 100.0],
                out,
                PopupSide::Above
            ),
            [100.0, 196.0, 200.0, 100.0]
        );
        assert_eq!(
            place_popup(
                [300.0, 300.0, 100.0, 30.0],
                [300.0, 40.0],
                out,
                PopupSide::AboveCentred
            ),
            [200.0, 256.0, 300.0, 40.0]
        );
        assert_eq!(
            place_popup(
                [0.0, 300.0, 100.0, 30.0],
                [300.0, 40.0],
                out,
                PopupSide::BelowCentred
            ),
            [8.0, 334.0, 300.0, 40.0]
        );
    }

    /// The Program's range names its table's entries and holds no shared command: the first
    /// and last of each shared block, and the blocks' counted ends, lie outside it.
    #[test]
    fn the_programs_commands_have_a_range_of_their_own() {
        assert_eq!(command::program_index(command::program(0)), Some(0));
        assert_eq!(
            command::program_index(command::program(u16::MAX)),
            Some(u16::MAX)
        );
        assert_eq!(command::program(u16::MAX) + 1, command::PROGRAM_END);
        for shared in [
            command::OPEN_OPERATION,
            command::REDO,
            command::select_workspace(u8::MAX),
            command::CAMERA_TURN_DOWN,
            command::move_to_workspace(u8::MAX),
            command::LAYOUT_FREE,
            command::SWITCH_RECENT_BACK,
        ] {
            assert_eq!(command::program_index(shared), None, "{shared:#x}");
        }
        assert_eq!(command::program_index(command::PROGRAM_END), None);
    }
}
