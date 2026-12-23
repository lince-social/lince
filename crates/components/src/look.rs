//! Component vocabulary for the shared control and canvas styles. Resolve every
//! colour and length through the same item theme as the control it accompanies.

pub use lince_controls::look::{
    ACCENT, BORDER, DANGER, EDGE, INK, MUTED, PANEL, RADIUS, SAND_BORDER, SAND_EDGE as CARD_EDGE,
    SAND_FILL as CARD, SAND_INK as CARD_INK, SAND_RADIUS, SELECTED, SURFACE as FIELD,
    SURFACE as RAISED, TABLE, Tr, WARNING as CODE, button_visual, field_visual, panel_visual,
    sand_visual as card_visual, tr, tr_text,
};
