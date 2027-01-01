#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScreenPin {
    pub anchor: [f32; 2],
    pub offset: [f32; 2],
    pub scale: f32,
}

impl ScreenPin {
    pub fn at(offset: [f32; 2]) -> ScreenPin {
        ScreenPin {
            anchor: [0.0, 0.0],
            offset,
            scale: 1.0,
        }
    }

    pub fn is_valid(&self) -> bool {
        self.anchor.iter().all(|a| (0.0..=1.0).contains(a))
            && self.offset.iter().all(|o| o.is_finite())
            && self.scale.is_finite()
            && self.scale > 0.0
    }

    pub fn place(&self, size: [f32; 2], area: [f32; 4]) -> [f32; 4] {
        let (w, h) = (size[0] * self.scale, size[1] * self.scale);
        let x = area[0] + self.anchor[0] * (area[2] - w) + self.offset[0];
        let y = area[1] + self.anchor[1] * (area[3] - h) + self.offset[1];
        [x, y, w, h]
    }

    pub fn moved_to(&self, top_left: [f32; 2], size: [f32; 2], area: [f32; 4]) -> ScreenPin {
        let (w, h) = (size[0] * self.scale, size[1] * self.scale);
        let offset = [
            top_left[0] - area[0] - self.anchor[0] * (area[2] - w),
            top_left[1] - area[1] - self.anchor[1] * (area[3] - h),
        ];
        ScreenPin { offset, ..*self }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CoverRect {
    Workspace,
    Usable,
    Output,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum WorkspaceControl {
    Corner,
    Toolbar,
    Panel { width: u16, reserve: u16 },
    Drawer,
    DrawerCorner,
    Button,
}

pub const EDIT_PANEL_SIZE: [f32; 2] = [420.0, 640.0];
pub const ZOOM_STEP: f64 = 1.2;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Visible {
    Always,
    EditMode,
    Shown(bool),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PopupSide {
    Below,
    Above,
    BelowCentred,
    AboveCentred,
    ItemActions,
    Beside,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SpatialTravel {
    Orbit,
    #[default]
    Fly,
    Walk,
}

impl SpatialTravel {
    pub fn name(self) -> &'static str {
        match self {
            SpatialTravel::Orbit => "Orbit",
            SpatialTravel::Fly => "Fly",
            SpatialTravel::Walk => "Walk",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CameraOp {
    Travel { mode: SpatialTravel, speed: f64 },
    Recenter,
    Zoom(f64),
    ZoomTo(f64),
    ResetZoom,
    BringHere,
    Frame {
        rect: [f64; 4],
        margin: f64,
        max_zoom: f64,
    },
}

pub mod layer {
    pub const CORNER: u8 = 5;
    pub const PANEL: u8 = 7;
    pub const FULLSCREEN: u8 = 8;
    pub const MENU: u8 = 9;
    pub const TOOLTIP: u8 = 10;
    pub const TUTORIAL: u8 = 11;
    pub const PICKER: u8 = 12;
    pub const CALL: u8 = 13;
}

pub mod command {
    pub const OPEN_OPERATION: u32 = 0x0001_0001;
    pub const DELETE_SELECTION: u32 = 0x0001_0002;
    pub const OPEN_OVERVIEW: u32 = 0x0001_0003;
    pub const TUTORIAL_RELEASE: u32 = 0x0001_0004;
    pub const GROUP: u32 = 0x0001_0005;
    pub const UNGROUP: u32 = 0x0001_0006;
    pub const DETACH: u32 = 0x0001_0007;
    pub const WORKSPACE_NEXT: u32 = 0x0001_0008;
    pub const WORKSPACE_PREVIOUS: u32 = 0x0001_0009;
    pub const CLOSE_OVERVIEW: u32 = 0x0001_000A;
    pub const WORKSPACE_BACK: u32 = 0x0001_000B;
    pub const PREVIEW_MOVE: u32 = 0x0001_000C;
    pub const UNDO: u32 = 0x0001_000D;
    pub const REDO: u32 = 0x0001_000E;
    pub const CLOSE_FOCUSED_WINDOW: u32 = 0x0001_000F;
    pub const LAYOUT_FREE: u32 = 0x0001_0400;
    pub const LAYOUT_COLUMNS: u32 = 0x0001_0401;
    pub const LAYOUT_ROW: u32 = 0x0001_0402;
    pub const LAYOUT_COLUMN: u32 = 0x0001_0403;
    pub const LAYOUT_GRID: u32 = 0x0001_0404;
    pub const TOGGLE_TILING: u32 = 0x0001_0405;
    pub const COLUMN_WIDTH_NEXT: u32 = 0x0001_0406;
    pub const COLUMN_WIDTH_PREVIOUS: u32 = 0x0001_0407;
    pub const FOCUS_LEFT: u32 = 0x0001_0408;
    pub const FOCUS_RIGHT: u32 = 0x0001_0409;
    pub const FOCUS_UP: u32 = 0x0001_040A;
    pub const FOCUS_DOWN: u32 = 0x0001_040B;
    pub const MOVE_LEFT: u32 = 0x0001_040C;
    pub const MOVE_RIGHT: u32 = 0x0001_040D;
    pub const MOVE_UP: u32 = 0x0001_040E;
    pub const MOVE_DOWN: u32 = 0x0001_040F;
    pub const TILED_VIEW: u32 = 0x0001_0410;
    pub const TOGGLE_FLOATING: u32 = 0x0001_0411;
    pub const TOGGLE_MAXIMISED: u32 = 0x0001_0412;
    pub const TOGGLE_FULLSCREEN: u32 = 0x0001_0413;
    pub const TOGGLE_WINDOWED_FULLSCREEN: u32 = 0x0001_0414;
    pub const MINIMISE: u32 = 0x0001_0415;
    pub const TAB_NEXT: u32 = 0x0001_0416;
    pub const TAB_PREVIOUS: u32 = 0x0001_0417;
    pub const TAB_JOIN_LEFT: u32 = 0x0001_0418;
    pub const TAB_JOIN_RIGHT: u32 = 0x0001_0419;
    pub const TAB_DETACH: u32 = 0x0001_041A;
    pub const TAB_MOVE_EARLIER: u32 = 0x0001_041B;
    pub const TAB_MOVE_LATER: u32 = 0x0001_041C;
    pub const TAB_DISSOLVE: u32 = 0x0001_041D;
    pub const TOGGLE_SCRATCH: u32 = 0x0001_041E;
    pub const SCRATCH_CALL: u32 = 0x0001_041F;
    pub const SWITCH_RECENT: u32 = 0x0001_0420;
    pub const SWITCH_RECENT_BACK: u32 = 0x0001_0421;
    pub const POINTER_MOVE: u32 = 0x0001_0500;
    pub const POINTER_RESIZE: u32 = 0x0001_0501;
    pub const RECORD_QUANTITY: u32 = 0x0001_0800;
    pub const RECORD_NEGATIVE: u32 = 0x0001_0801;
    pub const RECORD_ZERO: u32 = 0x0001_0802;
    pub const RECORD_POSITIVE: u32 = 0x0001_0803;
    pub const RECORD_STASH: u32 = 0x0001_0804;
    pub const RECORD_PREVIOUS: u32 = 0x0001_0805;
    pub const RECORD_NEXT: u32 = 0x0001_0806;
    pub const RECORD_APPLY: u32 = 0x0001_0807;
    pub const RECORD_RETRACT: u32 = 0x0001_0808;
    pub const RECORD_UNDO: u32 = 0x0001_0809;
    pub const RECORD_REDO: u32 = 0x0001_080A;
    pub const RECORD_LINK: u32 = 0x0001_080B;
    pub const RECORD_CUT: u32 = 0x0001_080C;
    pub const ITEM_WIDTH_SHRINK: u32 = 0x0001_0510;
    pub const ITEM_WIDTH_GROW: u32 = 0x0001_0511;
    pub const ITEM_HEIGHT_SHRINK: u32 = 0x0001_0512;
    pub const ITEM_HEIGHT_GROW: u32 = 0x0001_0513;
    pub const ROW_HEIGHT_NEXT: u32 = 0x0001_0514;
    pub const PIN_TOGGLE: u32 = 0x0001_0520;
    pub const BRING_TO_FRONT: u32 = 0x0001_0521;
    pub const BRING_FORWARD: u32 = 0x0001_0522;
    pub const SEND_BACKWARD: u32 = 0x0001_0523;
    pub const SEND_TO_BACK: u32 = 0x0001_0524;
    pub const FOCUS_TOGGLE: u32 = 0x0001_0530;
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
    pub const TAB_GROUP: u32 = 0x0001_0550;
    pub const TAB_ADD: u32 = 0x0001_0551;
    pub const WORLD_PIN_TOGGLE: u32 = 0x0001_0560;
    pub const FOLLOW_SLOPE_TOGGLE: u32 = 0x0001_0561;
    pub const EVENT_BOUNDARY_TOGGLE: u32 = 0x0001_0562;
    pub const CAMERA_BIND: u32 = 0x0001_0563;
    pub const CAMERA_UNBIND: u32 = 0x0001_0564;
    pub const POINTER_KEY: u32 = 0x2000_0000;

    pub const fn pointer_key(button: u32) -> u32 {
        POINTER_KEY | (button & 0xffff)
    }

    pub const SELECT_WORKSPACE: u32 = 0x0001_0100;

    pub const fn select_workspace(k: u8) -> u32 {
        SELECT_WORKSPACE + k as u32
    }

    pub const MOVE_TO_WORKSPACE: u32 = 0x0001_0300;

    pub const fn move_to_workspace(k: u8) -> u32 {
        MOVE_TO_WORKSPACE + k as u32
    }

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
    pub const CAMERA_USE: u32 = 0x0001_020f;
    pub const CAMERA_JUMP: u32 = 0x0001_020e;
    pub const ZOOM_IN: u32 = 0x0001_020c;
    pub const ZOOM_OUT: u32 = 0x0001_020d;

    pub const fn camera_bit(cmd: u32) -> Option<u16> {
        if cmd >= CAMERA_FORWARD && cmd <= CAMERA_ROLL_RIGHT || cmd == CAMERA_JUMP || cmd==CAMERA_USE {
            Some(1 << (cmd - CAMERA_FORWARD))
        } else {
            None
        }
    }

    pub const PROGRAM: u32 = 0x0002_0000;
    pub const PROGRAM_END: u32 = 0x0003_0000;

    pub const fn program(index: u16) -> u32 {
        PROGRAM + index as u32
    }

    pub const fn program_index(cmd: u32) -> Option<u16> {
        if cmd >= PROGRAM && cmd < PROGRAM_END {
            Some((cmd - PROGRAM) as u16)
        } else {
            None
        }
    }
}

pub const HIGHLIGHT_DIM: u32 = 0x8C00_0000;

pub const TOOLTIP_GAP: f32 = 8.0;
pub const TOOLTIP_INSET: f32 = 4.0;
pub const TOOLTIP_NS: u64 = 10_000_000_000;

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

pub const POPUP_GAP: f32 = 4.0;
pub const POPUP_MARGIN: f32 = 8.0;

pub fn place_popup(anchor: [f32; 4], size: [f32; 2], area: [f32; 4], side: PopupSide) -> [f32; 4] {
    let [ax, ay, aw, ah] = anchor;
    let (top, bottom) = (area[1] + POPUP_MARGIN, area[1] + area[3] - POPUP_MARGIN);
    let (left, right) = (area[0] + POPUP_MARGIN, area[0] + area[2] - POPUP_MARGIN);
    let below = (bottom - (ay + ah + POPUP_GAP)).max(0.0);
    let above = ((ay - POPUP_GAP) - top).max(0.0);
    if side == PopupSide::Beside {
        let w = size[0].min((right - left).max(0.));
        let h = size[1].min((bottom - top).max(0.));
        let x = if ax + aw + POPUP_GAP + w <= right || right - ax - aw >= ax - left {
            ax + aw + POPUP_GAP
        } else {
            ax - POPUP_GAP - w
        };
        return [
            x.clamp(left, (right - w).max(left)),
            (ay + (ah - h) * 0.5).clamp(top, (bottom - h).max(top)),
            w,
            h,
        ];
    }
    if side == PopupSide::ItemActions {
        let w = size[0].min((right - left).max(0.0));
        let h = size[1].min((bottom - top).max(0.0));
        let x = ax + (aw - w) * 0.5;
        let y = if above < h && below >= h {
            ay + ah + POPUP_GAP
        } else {
            ay - POPUP_GAP - h
        };
        return [
            x.clamp(left, (right - w).max(left)),
            y.clamp(top, (bottom - h).max(top)),
            w,
            h,
        ];
    }
    let go_below = match side {
        PopupSide::Below | PopupSide::BelowCentred => size[1] <= below || below >= above,
        _ => !(size[1] <= above || above >= below),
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
    fn item_actions_stay_whole_even_when_their_target_fills_the_screen() {
        let actions = |anchor| {
            place_popup(
                anchor,
                [800.0, 44.0],
                [0.0, 32.0, 720.0, 480.0],
                PopupSide::ItemActions,
            )
        };
        assert_eq!(
            actions([-40.0, -80.0, 980.0, 800.0]),
            [8.0, 40.0, 704.0, 44.0]
        );
        assert_eq!(actions([0.0, 50.0, 420.0, 450.0]), [8.0, 40.0, 704.0, 44.0]);
        assert_eq!(actions([0.0, 32.0, 300.0, 60.0]), [8.0, 96.0, 704.0, 44.0]);
        assert_eq!(
            actions([0.0, 464.0, 664.0, 48.0]),
            [8.0, 416.0, 704.0, 44.0]
        );
    }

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

    #[test]
    fn beside_centers_a_tall_panel_and_flips_it_near_the_edge() {
        let at = |x| {
            place_popup(
                [x, 380., 100., 40.],
                [340., 600.],
                [0., 0., 1200., 800.],
                PopupSide::Beside,
            )
        };
        assert_eq!(at(550.), [654., 100., 340., 600.]);
        assert_eq!(at(1000.), [656., 100., 340., 600.]);
    }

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
