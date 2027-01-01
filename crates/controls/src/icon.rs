use crate::look::{self, INK};
use crate::theme::{self, Token};
use lince_content::image::ImageKey;
use lince_content::reactive::RtExt;
use lince_content::rows::NodeIdx;
use lince_content::rows::NodeKind;
use lince_content::style::{Align, LayoutStyle};
use lince_content::world::World;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::{Arc, OnceLock};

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
    ChevronDown,
    ChevronRight,
    Eye,
    CopyPlus,
    Settings,
}

const COUNT: usize = crate::icon_art::COUNT;
const _: () = assert!(Icon::Settings as usize + 1 == COUNT);

pub const RASTER: u32 = 128;
pub const BASE_SIZE: f32 = 24.0;
pub const BASE_PADDING: f32 = 7.0;

pub fn png(icon: Icon) -> Arc<[u8]> {
    static PNGS: [OnceLock<Arc<[u8]>>; COUNT] = [const { OnceLock::new() }; COUNT];
    PNGS[icon as usize]
        .get_or_init(|| rasterise(crate::icon_art::source(icon as usize)))
        .clone()
}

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

struct Keys(RefCell<[Option<ImageKey>; COUNT * 2]>);

impl Default for Keys {
    fn default() -> Self {
        Keys(RefCell::new([None; COUNT * 2]))
    }
}

pub fn key(w: &mut World, icon: Icon) -> ImageKey {
    glyph_key(w, icon, false)
}

fn glyph_key(w: &mut World, icon: Icon, light: bool) -> ImageKey {
    let index = icon as usize + usize::from(light) * COUNT;
    let keys = match w.ext::<Keys>() {
        Some(k) => k,
        None => {
            let k = Rc::new(Keys::default());
            w.set_ext(k.clone());
            k
        }
    };
    if let Some(k) = keys.0.borrow()[index] {
        return k;
    }
    let bytes = if light {
        static LIGHT: [OnceLock<Arc<[u8]>>; COUNT] = [const { OnceLock::new() }; COUNT];
        LIGHT[icon as usize]
            .get_or_init(|| {
                let svg = crate::icon_art::source(icon as usize)
                    .replace(r#"stroke-width="2""#, r#"stroke-width="1.5""#)
                    .replace(r#"stroke-width="2.4""#, r#"stroke-width="1.5""#);
                rasterise(&svg)
            })
            .clone()
    } else {
        png(icon)
    };
    let k = w.image_from_bytes(bytes);
    keys.0.borrow_mut()[index] = Some(k);
    k
}

pub fn light_trigger(w: &mut World, parent: NodeIdx, icon: Icon, ink: u32) -> NodeIdx {
    let b = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::row()
            .fixed(32., 32.)
            .align(Align::Centre, Align::Centre),
        icon_button_visual(),
    );
    let k = glyph_key(w, icon, true);
    w.glyph_image(b, LayoutStyle::default().fixed(17., 17.), k, ink);
    b
}

pub fn light_button(
    w: &mut World,
    parent: NodeIdx,
    icon: Icon,
    name: &str,
    f: impl Fn(&mut World) + 'static,
) -> NodeIdx {
    let b = light_trigger(w, parent, icon, INK);
    look::make_button(w, b, Some(name.into()), f);
    look::tip(w, b, name, false);
    b
}

pub fn glyph(w: &mut World, parent: NodeIdx, icon: Icon, side: f32, colour: u32) -> NodeIdx {
    let k = key(w, icon);
    w.glyph_image(parent, LayoutStyle::default().fixed(side, side), k, colour)
}

pub fn chevron(w: &mut World, parent: NodeIdx, expanded: bool, colour: u32) -> NodeIdx {
    glyph(
        w,
        parent,
        if expanded {
            Icon::ChevronDown
        } else {
            Icon::ChevronRight
        },
        18.,
        colour,
    )
}

pub fn disclosure(
    w: &mut World,
    parent: NodeIdx,
    open: lince_content::reactive::Signal<bool>,
    colour: u32,
) {
    let slot = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::default().fixed(18., 18.),
        lince_content::style::Visual::NONE,
    );
    w.effect(move |w| {
        let expanded = w.get(open);
        w.untrack(|w| {
            chevron(w, slot, expanded, colour);
        });
    });
}

pub fn icon(w: &mut World, parent: NodeIdx, icon: Icon) -> NodeIdx {
    glyph(w, parent, icon, theme::size(Token::IconSize), INK)
}

pub use crate::look::control_visual as icon_button_visual;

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
    let item = w.rows.item[b as usize];
    w.effect(move |w| {
        w.track_theme();
        let local = w.theme_of(item);
        let s = size * local.size(theme::size(Token::IconSize)) / BASE_SIZE;
        let p = padding * local.size(theme::size(Token::IconPadding)) / BASE_PADDING;
        let ratio = local.padding();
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
    fn confirmation_is_a_tick_without_a_surrounding_ring() {
        let image = image::load_from_memory(&png(Icon::Check))
            .unwrap()
            .into_rgba8();
        assert!(
            image
                .rows()
                .take((RASTER / 5) as usize)
                .flatten()
                .all(|p| p[3] == 0)
        );
    }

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
