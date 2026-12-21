//! The old interface's icons and its icon button (`51684cbe:crates/interface/src/native/icons.rs`).
//!
//! Each icon is the old SVG ([`crate::icon_art`]), rasterised once per process, white with alpha,
//! into a small PNG that Content shows as a picture (`World::glyph_image`): its pixels are
//! multiplied by a colour that may be a theme reference, so an icon takes the theme's colour and
//! takes it again, in place, when the theme changes. No new GPU path: a picture prim with a tint.
//! A World makes each icon's picture once ([`key`]); every node showing it shares it.
//!
//! **The icon button** ([`icon_button`]) is the old `IconButton` with its default `IconStyle`: the
//! glyph "Icon size" square (24) in "Interface text and icons", "Icon padding" (7) around it inside
//! the "Control border thickness", on "Panel background" with an "Accent and focus" border and
//! "Button roundness". Its accessible name and tooltip are its label. The old canvas bar's smaller
//! buttons (`IconStyle { size: 20, padding: 6 }`) are [`icon_button_sized`]: authored at the default
//! theme's values and scaled, as the old ones were, by "Icon size" / 24 and "Icon padding" / 7.

use crate::look::{self, ACCENT, EDGE, INK, RADIUS, SURFACE};
use crate::theme::{self, Token};
use lince_content::image::ImageKey;
use lince_content::reactive::RtExt;
use lince_content::rows::NodeIdx;
use lince_content::rows::NodeKind;
use lince_content::style::{Align, LayoutStyle, Visual};
use lince_content::world::World;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::{Arc, OnceLock};

/// Shared icons, starting with the old atlas in its original order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(usize)]
pub enum Icon {
    Minus,
    Plus,
    Reset,
    Recenter,
    BringHere,
    Paintbrush,
    Close,
    Check,
    Workspaces,
    Palette,
    Store,
    Save,
    Pencil,
    Text,
    EditableText,
    Scroll,
    Grow,
    Circle,
    Square,
    Info,
    Bell,
    Pin,
    Forward,
    Backward,
    Back,
    Delete,
    General,
    Group,
    Ungroup,
    Attract,
    Repel,
    Play,
    Stop,
    Previous,
    Next,
    Person,
    Engine,
    Credits,
    Search,
    Copy,
    Detach,
    EventsLocal,
    EventsShared,
    Park,
    Keyboard,
    Floor,
    Sidebar,
}

const COUNT: usize = crate::icon_art::COUNT;
const _: () = assert!(Icon::Sidebar as usize + 1 == COUNT);

/// The side, in pixels, each icon is rasterised at (the old atlas's cells).
pub const RASTER: u32 = 128;
/// The old icon's default size and padding (`IconStyle::default()`), the values "Icon size" and
/// "Icon padding" have in the default theme: what [`icon_button_sized`]'s sizes are scaled from.
pub const BASE_SIZE: f32 = 24.0;
pub const BASE_PADDING: f32 = 7.0;

/// Icon `icon` as a PNG, white with alpha (made once per process).
pub fn png(icon: Icon) -> Arc<[u8]> {
    static PNGS: [OnceLock<Arc<[u8]>>; COUNT] = [const { OnceLock::new() }; COUNT];
    PNGS[icon as usize]
        .get_or_init(|| rasterise(crate::icon_art::source(icon as usize)))
        .clone()
}

/// An SVG drawn white at [`RASTER`] pixels, as straight-alpha RGBA in a PNG.
fn rasterise(svg: &str) -> Arc<[u8]> {
    use resvg::{tiny_skia, usvg};
    let svg = svg.replace("currentColor", "white");
    let mut pixmap = tiny_skia::Pixmap::new(RASTER, RASTER).expect("a non-empty icon raster");
    if let Ok(tree) = usvg::Tree::from_data(svg.as_bytes(), &usvg::Options::default()) {
        let k = RASTER as f32 / 24.0;
        resvg::render(
            &tree,
            tiny_skia::Transform::from_scale(k, k),
            &mut pixmap.as_mut(),
        );
    }
    let mut pixels = pixmap.take();
    for p in pixels.chunks_exact_mut(4) {
        p[..3].fill(255);
    }
    let mut out = std::io::Cursor::new(Vec::new());
    match image::RgbaImage::from_raw(RASTER, RASTER, pixels)
        .map(|img| img.write_to(&mut out, image::ImageFormat::Png))
    {
        Some(Ok(())) => out.into_inner().into(),
        _ => Arc::from(&[][..]),
    }
}

/// The World's pictures of the icons, made on first use.
struct Keys(RefCell<[Option<ImageKey>; COUNT]>);

impl Default for Keys {
    fn default() -> Self {
        Keys(RefCell::new([None; COUNT]))
    }
}

/// The picture of icon `icon` in this World (made once; every glyph of it shares it).
pub fn key(w: &mut World, icon: Icon) -> ImageKey {
    let keys = match w.ext::<Keys>() {
        Some(k) => k,
        None => {
            let k = Rc::new(Keys::default());
            w.set_ext(k.clone());
            k
        }
    };
    if let Some(k) = keys.0.borrow()[icon as usize] {
        return k;
    }
    let k = w.image_from_bytes(png(icon));
    keys.0.borrow_mut()[icon as usize] = Some(k);
    k
}

/// Icon `icon` as a `side` × `side` glyph in `colour` (a literal or a theme reference such as
/// [`look::INK`]). `side` is logical px, or a theme size (`theme::size(Token::IconSize)`).
pub fn glyph(w: &mut World, parent: NodeIdx, icon: Icon, side: f32, colour: u32) -> NodeIdx {
    let k = key(w, icon);
    w.glyph_image(parent, LayoutStyle::default().fixed(side, side), k, colour)
}

/// Icon `icon` at "Icon size" in "Interface text and icons", the old `icons::image`.
pub fn icon(w: &mut World, parent: NodeIdx, icon: Icon) -> NodeIdx {
    glyph(w, parent, icon, theme::size(Token::IconSize), INK)
}

/// The old icon button's frame: "Panel background", the accent border at "Control border
/// thickness", "Button roundness".
pub fn icon_button_visual() -> Visual {
    Visual {
        fill: SURFACE,
        border: EDGE,
        border_colour: ACCENT,
        radius: RADIUS,
        shadow: None,
    }
}

/// An icon button: icon `icon`, named and tooltipped `label`, running `f` when pressed (the old
/// `IconButton` with the default `IconStyle`). Its side is "Icon size" + 2 × ("Icon padding" +
/// "Control border thickness"): the border takes room in the box (Content's box model).
pub fn icon_button(
    w: &mut World,
    parent: NodeIdx,
    icon: Icon,
    label: &str,
    f: impl Fn(&mut World) + 'static,
) -> NodeIdx {
    let pad = theme::size(Token::IconPadding);
    let b = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::row()
            .pad(pad)
            .align(Align::Centre, Align::Centre),
        icon_button_visual(),
    );
    glyph(w, b, icon, theme::size(Token::IconSize), INK);
    look::make_button(w, b, Some(label.into()), f);
    look::tip(w, b, label, false);
    b
}

/// An icon button whose glyph is `size` and whose padding is `padding` at the default theme's
/// values (the old `IconStyle { size, padding }`), scaled by "Icon size" / 24 and "Icon padding"
/// / 7 as the old token metrics did. The sizes follow the theme: they are worked out again when it
/// changes, never per frame.
pub fn icon_button_sized(
    w: &mut World,
    parent: NodeIdx,
    icon: Icon,
    label: &str,
    size: f32,
    padding: f32,
    f: impl Fn(&mut World) + 'static,
) -> NodeIdx {
    let b = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::row().align(Align::Centre, Align::Centre),
        icon_button_visual(),
    );
    let g = glyph(w, b, icon, size, INK);
    w.effect(move |w| {
        let s = size * theme::number(w, Token::IconSize) / BASE_SIZE;
        let p = padding * theme::number(w, Token::IconPadding) / BASE_PADDING;
        let ratio = theme::number(w, Token::Padding) / lince_content::theme::BASE_PADDING;
        let p = if ratio > 0.0 { p / ratio } else { p };
        w.untrack(|w| {
            w.set_layout(g, LayoutStyle::default().fixed(s, s));
            w.set_layout(
                b,
                LayoutStyle::row()
                    .pad(p)
                    .align(Align::Centre, Align::Centre),
            );
        });
    });
    look::make_button(w, b, Some(label.into()), f);
    look::tip(w, b, label, false);
    b
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_rasterises_to_a_visible_white_glyph() {
        for i in 0..COUNT {
            let bytes = rasterise(crate::icon_art::source(i));
            let img = image::load_from_memory(&bytes).expect("a PNG").into_rgba8();
            assert_eq!(img.dimensions(), (RASTER, RASTER));
            assert!(img.pixels().any(|p| p[3] > 128), "icon {i} draws something");
            assert!(
                img.pixels()
                    .all(|p| p[0] == 255 && p[1] == 255 && p[2] == 255),
                "icon {i} is white"
            );
        }
    }
}
