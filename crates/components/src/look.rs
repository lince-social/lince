pub use lince_controls::look::{
    ACCENT, BORDER, DANGER, EDGE, INK, MUTED, PANEL, RADIUS, SAND_BORDER, SAND_EDGE as CARD_EDGE,
    SAND_FILL as CARD, SAND_INK as CARD_INK, SAND_RADIUS, SELECTED, SURFACE as FIELD,
    SURFACE as RAISED, TABLE, Tr, WARNING as CODE, button_visual, field_visual, panel_visual,
    sand_visual as card_visual, tr, tr_text,
};

pub fn lynx_palette(
    w: &mut lince_content::world::World,
    item: Option<lince_content::vocab::ItemId>,
) -> crate::lynx::Palette {
    use lince_controls::theme::{self, Token, TokenValue};

    let themes = theme::themes(w);
    themes.track(w);
    let color = |t| match themes.resolve(item, t).0 {
        TokenValue::Color([r, g, b, _]) => [r, g, b],
        _ => unreachable!(),
    };
    let mut pair = [color(Token::SandBackground), color(Token::SandInk)];
    pair.sort_by_key(|&[r, g, b]| 2126 * u32::from(r) + 7152 * u32::from(g) + 722 * u32::from(b));
    let [dark, light] = pair;
    crate::lynx::Palette {
        light,
        dark,
        accent: color(Token::Accent),
    }
}
