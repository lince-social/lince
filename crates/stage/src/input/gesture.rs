use lince_wire::{Mods, button};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    #[default]
    Normal,
    Edit,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Under {
    Background,
    Item {
        size: [f32; 2],
        at: [f32; 2],
        units_per_px: f32,
        tiled: bool,
        handles_right_click: bool,
        control: bool,
    },
}

pub mod edges {
    pub const LEFT: u8 = 1;
    pub const RIGHT: u8 = 2;
    pub const TOP: u8 = 4;
    pub const BOTTOM: u8 = 8;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gesture {
    Content,
    Pan,
    Move,
    Resize(u8),
    Select,
    Nothing,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Drag {
    Move,
    Resize,
}

pub const EDGE_PX: f32 = 12.0;

pub fn edges_at(size: [f32; 2], at: [f32; 2], units_per_px: f32) -> u8 {
    let zx = (EDGE_PX * units_per_px).min(size[0] * 0.25);
    let zy = (EDGE_PX * units_per_px).min(size[1] * 0.25);
    let mut e = 0;
    if at[0] < zx {
        e |= edges::LEFT;
    } else if at[0] > size[0] - zx {
        e |= edges::RIGHT;
    }
    if at[1] < zy {
        e |= edges::TOP;
    } else if at[1] > size[1] - zy {
        e |= edges::BOTTOM;
    }
    e
}

pub fn decide(mode: Mode, btn: u32, mods: Mods, under: Under, drag: Option<Drag>) -> Gesture {
    let ctrl = mods.0 & Mods::CTRL != 0;
    match under {
        Under::Background => match btn {
            button::RIGHT if ctrl => Gesture::Select,
            button::LEFT | button::RIGHT | button::MIDDLE => Gesture::Pan,
            _ => Gesture::Nothing,
        },
        Under::Item {
            size,
            at,
            units_per_px,
            tiled,
            handles_right_click,
            control,
        } => {
            if btn == button::RIGHT && ctrl {
                return Gesture::Select;
            }
            if let Some(drag) = drag {
                if tiled {
                    return Gesture::Nothing;
                }
                return match drag {
                    Drag::Move => Gesture::Move,
                    Drag::Resize => {
                        let e = edges_at(size, at, units_per_px);
                        Gesture::Resize(if e != 0 { e } else { nearest_corner(size, at) })
                    }
                };
            }
            match btn {
                button::RIGHT if handles_right_click => Gesture::Content,
                button::RIGHT => {
                    if tiled {
                        Gesture::Nothing
                    } else {
                        Gesture::Move
                    }
                }
                button::LEFT if mode == Mode::Edit && !tiled && !control => {
                    match edges_at(size, at, units_per_px) {
                        0 => Gesture::Move,
                        e => Gesture::Resize(e),
                    }
                }
                button::LEFT | button::MIDDLE => Gesture::Content,
                _ => Gesture::Content,
            }
        }
    }
}

fn nearest_corner(size: [f32; 2], at: [f32; 2]) -> u8 {
    let x = if at[0] < size[0] * 0.5 {
        edges::LEFT
    } else {
        edges::RIGHT
    };
    let y = if at[1] < size[1] * 0.5 {
        edges::TOP
    } else {
        edges::BOTTOM
    };
    x | y
}

pub fn resized(size: [f32; 2], e: u8, d: [f32; 2], min: [f32; 2]) -> ([f32; 2], [f32; 2]) {
    let (mut x0, mut y0, mut x1, mut y1) = (0.0f32, 0.0f32, size[0], size[1]);
    if e & edges::LEFT != 0 {
        x0 = (x0 + d[0]).min(x1 - min[0]);
    }
    if e & edges::RIGHT != 0 {
        x1 = (x1 + d[0]).max(x0 + min[0]);
    }
    if e & edges::TOP != 0 {
        y0 = (y0 + d[1]).min(y1 - min[1]);
    }
    if e & edges::BOTTOM != 0 {
        y1 = (y1 + d[1]).max(y0 + min[1]);
    }
    ([x0, y0], [x1 - x0, y1 - y0])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(mode: Mode, btn: u32, mods: Mods, under: Under) -> Gesture {
        let drag = crate::input::bindings::Bindings::default().drag(mods, btn);
        decide(mode, btn, mods, under, drag)
    }

    fn item(at: [f32; 2]) -> Under {
        Under::Item {
            size: [320.0, 96.0],
            at,
            units_per_px: 1.0,
            tiled: false,
            handles_right_click: false,
            control: false,
        }
    }

    fn control(at: [f32; 2]) -> Under {
        Under::Item {
            size: [320.0, 96.0],
            at,
            units_per_px: 1.0,
            tiled: false,
            handles_right_click: false,
            control: true,
        }
    }

    #[test]
    fn the_table_of_05d_section_3() {
        let none = Mods::default();
        let ctrl = Mods(Mods::CTRL);
        let logo = Mods(Mods::SUPER);
        use Gesture::*;
        assert_eq!(d(Mode::Normal, button::LEFT, none, Under::Background), Pan);
        assert_eq!(d(Mode::Edit, button::LEFT, none, Under::Background), Pan);
        assert_eq!(d(Mode::Normal, button::RIGHT, none, Under::Background), Pan);
        assert_eq!(
            d(Mode::Normal, button::LEFT, none, item([100.0, 40.0])),
            Content
        );
        assert_eq!(
            d(Mode::Normal, button::LEFT, none, item([2.0, 2.0])),
            Content,
            "normal mode: no resize zones"
        );
        assert_eq!(d(Mode::Edit, button::LEFT, none, item([100.0, 40.0])), Move);
        assert_eq!(
            d(Mode::Edit, button::LEFT, none, item([2.0, 40.0])),
            Resize(edges::LEFT)
        );
        assert_eq!(
            d(Mode::Edit, button::LEFT, none, item([318.0, 94.0])),
            Resize(edges::RIGHT | edges::BOTTOM)
        );
        assert_eq!(
            d(Mode::Normal, button::RIGHT, none, item([100.0, 40.0])),
            Move
        );
        assert_eq!(
            d(Mode::Edit, button::RIGHT, none, item([100.0, 40.0])),
            Move
        );
        assert_eq!(
            d(Mode::Normal, button::RIGHT, ctrl, item([100.0, 40.0])),
            Select
        );
        assert_eq!(
            d(Mode::Normal, button::RIGHT, ctrl, Under::Background),
            Select
        );
        assert_eq!(
            d(Mode::Normal, button::LEFT, logo, item([100.0, 40.0])),
            Move
        );
        assert_eq!(
            d(Mode::Normal, button::RIGHT, logo, item([300.0, 80.0])),
            Resize(edges::RIGHT | edges::BOTTOM)
        );
        let tiled = Under::Item {
            size: [320.0, 96.0],
            at: [2.0, 2.0],
            units_per_px: 1.0,
            tiled: true,
            handles_right_click: false,
            control: false,
        };
        assert_eq!(
            d(Mode::Edit, button::LEFT, none, tiled),
            Content,
            "a tiled item is not resized"
        );
        assert_eq!(
            d(Mode::Normal, button::RIGHT, none, tiled),
            Nothing,
            "nor moved"
        );
    }

    #[test]
    fn in_edit_mode_a_control_takes_its_press_and_mod_drag_moves_whatever_is_under_the_pointer() {
        let none = Mods::default();
        let logo = Mods(Mods::SUPER);
        use Gesture::*;
        assert_eq!(
            d(Mode::Edit, button::LEFT, none, control([100.0, 40.0])),
            Content
        );
        assert_eq!(
            d(Mode::Edit, button::LEFT, none, control([2.0, 40.0])),
            Content,
            "a control at the edge"
        );
        assert_eq!(
            d(Mode::Normal, button::LEFT, none, control([100.0, 40.0])),
            Content
        );
        assert_eq!(d(Mode::Edit, button::LEFT, none, item([100.0, 40.0])), Move);
        assert_eq!(
            d(Mode::Edit, button::LEFT, none, item([2.0, 40.0])),
            Resize(edges::LEFT)
        );
        assert_eq!(
            d(Mode::Normal, button::LEFT, none, item([100.0, 40.0])),
            Content
        );
        assert_eq!(
            d(Mode::Normal, button::LEFT, logo, control([100.0, 40.0])),
            Move
        );
        assert_eq!(
            d(Mode::Edit, button::RIGHT, logo, control([300.0, 80.0])),
            Resize(edges::RIGHT | edges::BOTTOM)
        );
        let window = Under::Item {
            size: [320.0, 96.0],
            at: [100.0, 40.0],
            units_per_px: 1.0,
            tiled: false,
            handles_right_click: true,
            control: true,
        };
        assert_eq!(
            d(Mode::Edit, button::LEFT, none, window),
            Content,
            "a window's surface is the program's"
        );
        assert_eq!(d(Mode::Edit, button::LEFT, logo, window), Move);
        for mode in [Mode::Normal, Mode::Edit] {
            assert_eq!(d(mode, button::RIGHT, none, window), Content);
            assert_eq!(d(mode, button::RIGHT, none, control([100.0, 40.0])), Move);
            assert_eq!(d(mode, button::RIGHT, Mods(Mods::CTRL), window), Select);
        }
        let mut b = crate::input::bindings::Bindings::default();
        let key = lince_wire::screen::command::pointer_key;
        b.bind(
            crate::input::bindings::Chord::new(logo, key(button::LEFT)),
            None,
        );
        b.bind(
            crate::input::bindings::Chord::new(Mods(Mods::ALT), key(button::MIDDLE)),
            Some(lince_wire::screen::command::POINTER_MOVE),
        );
        assert_eq!(b.drag(Mods(Mods::ALT), button::MIDDLE), Some(Drag::Move));
        assert_eq!(b.drag(logo, button::LEFT), None);
        assert_eq!(
            decide(
                Mode::Normal,
                button::MIDDLE,
                Mods(Mods::ALT),
                control([100.0, 40.0]),
                b.drag(Mods(Mods::ALT), button::MIDDLE)
            ),
            Move
        );
        assert_eq!(
            decide(
                Mode::Normal,
                button::LEFT,
                logo,
                item([100.0, 40.0]),
                b.drag(logo, button::LEFT)
            ),
            Content
        );
    }

    #[test]
    fn the_edge_zone_is_12_px_and_at_most_a_quarter_of_the_item() {
        assert_eq!(edges_at([320.0, 96.0], [11.0, 50.0], 1.0), edges::LEFT);
        assert_eq!(edges_at([320.0, 96.0], [13.0, 50.0], 1.0), 0);
        assert_eq!(edges_at([320.0, 96.0], [40.0, 50.0], 4.0), edges::LEFT);
        assert_eq!(edges_at([40.0, 40.0], [11.0, 20.0], 1.0), 0);
        assert_eq!(edges_at([40.0, 40.0], [9.0, 20.0], 1.0), edges::LEFT);
    }

    #[test]
    fn a_resize_keeps_the_opposite_edges_and_a_minimum_size() {
        assert_eq!(
            resized([100.0, 50.0], edges::RIGHT, [20.0, 5.0], [10.0, 10.0]),
            ([0.0, 0.0], [120.0, 50.0])
        );
        assert_eq!(
            resized(
                [100.0, 50.0],
                edges::LEFT | edges::TOP,
                [10.0, 10.0],
                [10.0, 10.0]
            ),
            ([10.0, 10.0], [90.0, 40.0])
        );
        assert_eq!(
            resized([100.0, 50.0], edges::LEFT, [200.0, 0.0], [10.0, 10.0]),
            ([90.0, 0.0], [10.0, 50.0])
        );
    }
}
