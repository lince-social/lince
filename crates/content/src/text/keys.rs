//! XKB keysyms of the keys native fields act on. Text comes from the Stage with the key
//! (`UiEvent::Key::text`, composed there from the keymap and the compose state, R8); Content
//! never maps keysyms to characters (`main`, 24 November).

pub mod keysym {
    pub const BACKSPACE: u32 = 0xff08;
    pub const TAB: u32 = 0xff09;
    /// Tab with Shift held, as XKB gives it: backwards, whatever the modifiers say.
    pub const ISO_LEFT_TAB: u32 = 0xfe20;
    pub const RETURN: u32 = 0xff0d;
    pub const ESCAPE: u32 = 0xff1b;
    pub const DELETE: u32 = 0xffff;
    pub const HOME: u32 = 0xff50;
    pub const LEFT: u32 = 0xff51;
    pub const UP: u32 = 0xff52;
    pub const RIGHT: u32 = 0xff53;
    pub const DOWN: u32 = 0xff54;
    pub const END: u32 = 0xff57;
    pub const SPACE: u32 = 0x20;
    pub const LOWER_A: u32 = 0x61;
    pub const LOWER_C: u32 = 0x63;
    pub const LOWER_V: u32 = 0x76;
    pub const LOWER_X: u32 = 0x78;
    pub const LOWER_Z: u32 = 0x7a;
    pub const LOWER_Y: u32 = 0x79;
    /// With Shift held, letters come as their capitals.
    pub const UPPER_Z: u32 = 0x5a;
    pub const PAGE_UP: u32 = 0xff55;
    pub const PAGE_DOWN: u32 = 0xff56;
    pub const LOWER_F: u32 = 0x66;
    pub const LOWER_S: u32 = 0x73;
    pub const F3: u32 = 0xffc0;
}
