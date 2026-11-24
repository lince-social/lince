//! The shell's own items in screen layers (overlay views): how Chrome asks the Stage to cover,
//! show, stack and anchor them (design: `05ac` shell UI, `05m` §10 layers, `05d` §6–7).
//!
//! Shell items live in a screen workspace shown by an overlay view (one unit per logical px from
//! the output's top-left). Their content is ordinary native content; these requests only decide
//! their boxes, their visibility, their stacking and the keys they take.

/// The rectangle a covering item keeps (`ShellRequest::Cover`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CoverRect {
    /// The output's usable rectangle: below the bars; the edit panel does not shrink it.
    Usable,
    /// The whole output (Overview, dialogs, the tutorial).
    Output,
}

/// When a shell item is shown (`ShellRequest::Visible`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Visible {
    Always,
    /// Exactly while edit mode is on, flipped in the same frame as the mode.
    EditMode,
    /// Shown or hidden by request.
    Shown(bool),
}

/// Which side of its control a popup prefers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PopupSide {
    Below,
    Above,
}

/// Stacking of shell items (`05m` §10): a higher layer is drawn above and hit first. Every layer
/// is above the canvas.
pub mod layer {
    pub const CORNER: u8 = 5;
    pub const PANEL: u8 = 7;
    pub const MENU: u8 = 8;
    pub const TOOLTIP: u8 = 9;
    pub const TUTORIAL: u8 = 10;
    pub const CALL: u8 = 11;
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
}

/// Gap between a control and its popup, logical px.
pub const POPUP_GAP: f32 = 4.0;
/// How far inside the output a popup stays, logical px.
pub const POPUP_MARGIN: f32 = 8.0;

/// Where a popup of `size` goes for a control whose box on screen is `anchor` (x, y, w, h),
/// inside `area` (the output): on the preferred side with a gap of [`POPUP_GAP`]; on the other
/// side when there is no room and the other side has more; shifted to stay [`POPUP_MARGIN`]
/// inside; never taller or wider than the room (its content then scrolls). Chrome's
/// `overlay::place_popup`, mirrored: the Stage applies it while the control moves.
pub fn place_popup(anchor: [f32; 4], size: [f32; 2], area: [f32; 4], side: PopupSide) -> [f32; 4] {
    let [ax, ay, aw, ah] = anchor;
    let (top, bottom) = (area[1] + POPUP_MARGIN, area[1] + area[3] - POPUP_MARGIN);
    let (left, right) = (area[0] + POPUP_MARGIN, area[0] + area[2] - POPUP_MARGIN);
    let below = (bottom - (ay + ah + POPUP_GAP)).max(0.0);
    let above = ((ay - POPUP_GAP) - top).max(0.0);
    let go_below = match side {
        PopupSide::Below => size[1] <= below || below >= above,
        PopupSide::Above => !(size[1] <= above || above >= below),
    };
    let room = if go_below { below } else { above };
    let h = size[1].min(room.max(0.0)).min(bottom - top).max(0.0);
    let y = if go_below { ay + ah + POPUP_GAP } else { ay - POPUP_GAP - h };
    let w = size[0].max(aw.min(right - left)).min(right - left).max(0.0);
    let x = ax.clamp(left, (right - w).max(left));
    [x, y.clamp(top, (bottom - h).max(top)), w, h]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Chrome's own cases, so the two copies stay one rule.
    #[test]
    fn a_popup_goes_below_its_control_and_flips_when_there_is_no_room() {
        let out = [0.0, 0.0, 800.0, 600.0];
        assert_eq!(place_popup([100.0, 100.0, 200.0, 30.0], [160.0, 120.0], out, PopupSide::Below), [100.0, 134.0, 200.0, 120.0]);
        assert_eq!(place_popup([100.0, 520.0, 200.0, 30.0], [200.0, 120.0], out, PopupSide::Below), [100.0, 396.0, 200.0, 120.0]);
        let r = place_popup([700.0, 100.0, 90.0, 30.0], [300.0, 100.0], out, PopupSide::Below);
        assert_eq!(r[0] + r[2], 792.0);
        let r = place_popup([100.0, 280.0, 100.0, 30.0], [100.0, 900.0], out, PopupSide::Below);
        assert_eq!(r, [100.0, 314.0, 100.0, 278.0]);
        // Asked above with room above: above.
        assert_eq!(place_popup([100.0, 300.0, 200.0, 30.0], [200.0, 100.0], out, PopupSide::Above), [100.0, 196.0, 200.0, 100.0]);
    }
}
