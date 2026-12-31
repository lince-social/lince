use super::{BODY, BUTTON_MIN_H, BUTTON_PAD, CONTROL, INK, Token, mixed, text};
use crate::icon::{self, Icon};
use lince_content::rows::NodeIdx;
use lince_content::style::{LayoutStyle, Visual};
use lince_content::world::World;

pub const SCALE: f32 = 0.9;
pub const SIDE: f32 = 40.0 * SCALE;
pub const BUTTON: Visual = Visual {
    border_colour: mixed(Token::Surface, Token::Ink, 8),
    ..CONTROL
};

pub fn style_label(w: &mut World, button: NodeIdx) {
    let scope = w.styles.scope_of(w.rows.item[button as usize]);
    let style = w.styles.intern_text_in(scope, text(BODY * SCALE, INK));
    w.set_text_style(button, style);
    w.set_visual(button, BUTTON);
    w.set_layout(
        button,
        LayoutStyle::default()
            .pad_xy(BUTTON_PAD[0] * SCALE, BUTTON_PAD[1] * SCALE)
            .min_h(BUTTON_MIN_H * SCALE),
    );
}

pub fn icon_button(
    w: &mut World,
    parent: NodeIdx,
    glyph: Icon,
    label: &str,
    action: impl Fn(&mut World) + 'static,
) -> NodeIdx {
    const GLYPH: f32 = icon::BASE_SIZE * SCALE;
    const PADDING: f32 = (SIDE - GLYPH) * 0.5 - super::LINE;
    let button = icon::icon_button_sized(w, parent, glyph, label, GLYPH, PADDING, action);
    w.set_visual(button, BUTTON);
    button
}
