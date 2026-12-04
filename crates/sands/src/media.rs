//! The Image Sand and the Link Sand, and the preview of a dropped
//! picture that the file components' drop chooser hosts.
//!
//! **A picture is Content's picture** (`World::image_source`): fetched once per source, decoded at
//! the size it is shown, its bytes let go when nothing shows it. A picture's file is a grant
//! (`05u` #40): the Sand holds the grant's source, from a drop or from the interface's picker,
//! never a path; a picture on the web is its address.
//!
//! **A Link Sand opens nothing itself**: "Open in browser" sends [`OPEN_IN_BROWSER`] with the
//! address, and the Program opens it.

use lince_content::image::ImageFit;
use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::{Live, NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{Align, LayoutStyle, Sizing, Visual};
use lince_content::view_state::PerItem;
use lince_content::vocab::{FileMode, FileScope, ItemId};
use lince_content::world::{Builder, ShellEvent, World};
use lince_controls::look::{self, BODY, INK, SMALL};
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

/// The sizes of an Image Sand and of a Link Sand (M1, M20).
pub const IMAGE_SIZE: [f32; 2] = [520.0, 420.0];
pub const LINK_SIZE: [f32; 2] = [460.0, 150.0];
/// The most bytes of a picture that are read (M5).
pub const MAX_IMAGE_BYTES: u64 = 64 << 20;
/// The longest address a Link Sand keeps (M22).
pub const MAX_URL_BYTES: usize = 2048;
/// A dropped picture's preview on the canvas: the old preview's 45 % (of 255).
pub const PREVIEW_ALPHA: u8 = 115;
pub const IMAGE_TITLE: &str = "Image Sand";
pub const LINK_TITLE: &str = "Link Sand";
pub const CHOOSE: &str = "Choose an image";
pub const ACCEPTS: &str = "The Image Sand accepts PNG, JPEG, GIF and WebP.";
pub const ADDRESS: &str = "Link address";
pub const OPEN: &str = "Open in browser";

/// The named event "Open in browser" sends from the root, carrying the address (`Arc<str>`): the
/// Program opens it in the user's browser.
pub const OPEN_IN_BROWSER: &str = "open-in-browser";

/// Whether a file of this name, or an address ending in it, is a picture the Image Sand shows
/// (M4): by its extension, nothing is opened to find out.
pub fn is_picture(name: &str) -> bool {
    let path = name.split(['?', '#']).next().unwrap_or(name);
    let extension = path
        .rsplit_once('.')
        .map_or("", |(_, e)| e)
        .to_ascii_lowercase();
    matches!(extension.as_str(), "png" | "jpg" | "jpeg" | "gif" | "webp")
}

/// An address a Link Sand keeps (M22): HTTP or HTTPS, with a host and without credentials, at
/// most [`MAX_URL_BYTES`], no spaces or control characters.
pub fn web_url(text: &str) -> Result<Arc<str>, &'static str> {
    let t = text.trim();
    if t.len() > MAX_URL_BYTES || t.chars().any(|c| c.is_control() || c == ' ') {
        return Err("The URL is too long or contains control characters.");
    }
    let rest = t
        .strip_prefix("https://")
        .or_else(|| t.strip_prefix("http://"))
        .ok_or("Enter a valid HTTP or HTTPS URL.")?;
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    if host.is_empty() {
        return Err("Enter a valid HTTP or HTTPS URL.");
    }
    if host.contains('@') {
        return Err("Use HTTP or HTTPS without a username or password in the URL.");
    }
    Ok(Arc::from(t))
}

/// An Image Sand's settings: its picture's source — a grant's (`file:<token>`), or an address —
/// and the name to show for it. No source: the Sand asks for a picture.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ImageDef {
    pub source: Arc<str>,
    pub name: Arc<str>,
}

/// A Link Sand's settings: its address (empty until one is entered).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LinkDef {
    pub url: Arc<str>,
}

struct KeptImage {
    source: Signal<Arc<str>>,
    name: Signal<Arc<str>>,
    /// Why the last choice was not taken.
    status: Signal<Arc<str>>,
    version: Cell<u64>,
}

struct KeptLink {
    url: Signal<Arc<str>>,
    status: Signal<Arc<str>>,
    version: Cell<u64>,
}

/// The kept state of the Image Sands and the Link Sands, by item.
#[derive(Default)]
pub struct Store {
    images: PerItem<KeptImage>,
    links: PerItem<KeptLink>,
}

impl std::fmt::Debug for Store {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("media::Store")
            .field("images", &self.images.items())
            .field("links", &self.links.items())
            .finish()
    }
}

impl Store {
    pub fn image_settings(&self, w: &World, item: ItemId) -> Option<ImageDef> {
        let k = self.images.get(w, item)?;
        Some(ImageDef {
            source: w.peek(k.source)?,
            name: w.peek(k.name)?,
        })
    }

    pub fn link_settings(&self, w: &World, item: ItemId) -> Option<LinkDef> {
        let k = self.links.get(w, item)?;
        Some(LinkDef {
            url: w.peek(k.url)?,
        })
    }

    /// How many times what `item` saves has changed.
    pub fn version(&self, w: &World, item: ItemId) -> Option<u64> {
        self.images
            .get(w, item)
            .map(|k| k.version.get())
            .or_else(|| self.links.get(w, item).map(|k| k.version.get()))
    }

    pub fn forget(&self, w: &mut World, item: ItemId) {
        self.images.forget(w, item);
        self.links.forget(w, item);
    }

    /// The kept state of Image Sand `item`: it hears the picker's answer from then on.
    fn keep_image(self: &Rc<Self>, w: &mut World, item: ItemId, def: &ImageDef) -> Rc<KeptImage> {
        let made = self.images.get(w, item).is_none();
        let k = self.images.get_or_make(w, item, |w| KeptImage {
            source: w.signal(def.source.clone()),
            name: w.signal(def.name.clone()),
            status: w.signal(Arc::from("")),
            version: Cell::new(0),
        });
        if made {
            let heard = k.clone();
            self.images.within(w, item, |w| {
                w.on_shell(Rc::new(move |w: &mut World, ev: &ShellEvent| match ev {
                    ShellEvent::FileGranted { item: to, grants } if *to == item => {
                        let Some(g) = grants.first() else { return };
                        if !is_picture(&g.name) {
                            return w.set(heard.status, Arc::from(ACCEPTS));
                        }
                        w.set(heard.status, Arc::from(""));
                        w.set(heard.name, Arc::from(&*g.name));
                        w.set(heard.source, Arc::from(&*g.source));
                        heard.version.set(heard.version.get().wrapping_add(1));
                    }
                    ShellEvent::FileRefused { item: to, reason }
                        if *to == item && **reason != *lince_content::files::CANCELLED =>
                    {
                        w.set(heard.status, Arc::from(&**reason))
                    }
                    _ => {}
                }));
            });
        }
        k
    }

    fn keep_link(&self, w: &mut World, item: ItemId, def: &LinkDef) -> Rc<KeptLink> {
        self.links.get_or_make(w, item, |w| KeptLink {
            url: w.signal(def.url.clone()),
            status: w.signal(Arc::from("")),
            version: Cell::new(0),
        })
    }
}

/// The old media Sand's frame: the panel background ("Panel background"), no border, 12 px of
/// padding, 8 px between its rows; its text in the interface text colour.
fn frame(w: &mut World, root: NodeIdx) -> NodeIdx {
    let frame = w.node(
        root,
        NodeKind::Box,
        LayoutStyle::column()
            .w(Sizing::Fill(1.0))
            .h(Sizing::Fill(1.0))
            .pad(12.0)
            .gap(8.0)
            .clip(),
        Visual {
            fill: look::PANEL,
            ..Visual::NONE
        },
    );
    look::block_input(w, frame);
    frame
}

/// The size of a media Sand's title, of its picture's name and of its status line.
const TITLE: f32 = 22.0;
const NAME: f32 = 13.0;
const STATUS: f32 = 12.0;
/// What the Image Sand says until its picture is decoded (the old one's).
pub const OPENING: &str = "Opening image…";

/// The builder of an Image Sand: its picture as large as fits, or, without one, what it accepts
/// and "Choose an image" (the interface's picker; the file is granted for reading).
pub fn image(store: Rc<Store>, def: ImageDef) -> Builder {
    Rc::new(move |w: &mut World, item: ItemId, root: NodeIdx| {
        let k = store.keep_image(w, item, &def);
        w.effect(move |w| {
            let (source, name) = (w.get(k.source), w.get(k.name));
            let k = k.clone();
            w.untrack(move |w| {
                let col = frame(w, root);
                look::label(w, col, TITLE, INK, IMAGE_TITLE);
                if source.is_empty() {
                    look::paragraph(
                        w,
                        col,
                        SMALL,
                        INK,
                        "PNG, JPEG, GIF and WebP. Display only; no Record is created.",
                    );
                    look::boxed_button(
                        w,
                        col,
                        LayoutStyle::row().h(Sizing::Fixed(36.0)).pad(8.0),
                        CHOOSE,
                        move |w| {
                            w.pick_file(item, FileMode::Read, FileScope::File, true);
                        },
                    );
                    let status = k.status;
                    look::status(w, col, "Image Sand status", move |w| w.get(status));
                    return;
                }
                look::label(w, col, NAME, INK, &name);
                let size: Signal<Option<Signal<Option<[u32; 2]>>>> = w.signal(None);
                let said = w.bound_label(
                    col,
                    LayoutStyle::default().w(Sizing::Fill(1.0)),
                    look::text(STATUS, INK),
                    move |w| match w.get(size).and_then(|s| w.get(s)) {
                        Some([width, height]) => {
                            Arc::from(format!("{width} × {height} · Display only"))
                        }
                        None => Arc::from(OPENING),
                    },
                );
                w.semantics(
                    said,
                    Semantics {
                        role: Role::Label,
                        name: Some("Image Sand status".into()),
                        live: Some(Live::Polite),
                        ..Default::default()
                    },
                );
                let alt: Arc<str> = if name.is_empty() {
                    Arc::from(IMAGE_TITLE)
                } else {
                    name
                };
                let picture = w.image_source(
                    col,
                    LayoutStyle::default()
                        .w(Sizing::Fill(1.0))
                        .h(Sizing::Fill(1.0)),
                    Visual::NONE,
                    &source,
                    MAX_IMAGE_BYTES,
                    ImageFit::Contain,
                );
                let natural = w.image_natural(picture);
                w.set(size, Some(natural));
                w.semantics(
                    picture,
                    Semantics {
                        role: Role::Image,
                        name: Some(alt),
                        ..Default::default()
                    },
                );
                w.summary_picture(item, &source, MAX_IMAGE_BYTES, ImageFit::Contain);
            });
        });
    })
}

/// The builder of a Link Sand: its address in a field (Enter keeps a valid one) and "Open in
/// browser".
pub fn link(store: Rc<Store>, def: LinkDef) -> Builder {
    Rc::new(move |w: &mut World, item: ItemId, root: NodeIdx| {
        let k = store.keep_link(w, item, &def);
        let col = frame(w, root);
        look::label(w, col, TITLE, INK, LINK_TITLE);
        let start = w.peek(k.url).unwrap_or_default();
        let field = look::input(
            w,
            col,
            LayoutStyle::default()
                .w(Sizing::Fill(1.0))
                .h(Sizing::Fixed(34.0))
                .pad(7.0),
            ADDRESS,
            &start,
            MAX_URL_BYTES,
        );
        let k1 = k.clone();
        look::on_submit(w, field, move |w| {
            match web_url(&look::field_text(w, field)) {
                Ok(url) => {
                    w.set(k1.status, Arc::from(""));
                    if w.peek(k1.url).as_deref() != Some(&*url) {
                        w.set(k1.url, url);
                        k1.version.set(k1.version.get().wrapping_add(1));
                    }
                }
                Err(why) => w.set(k1.status, Arc::from(why)),
            }
        });
        let row = w.node(
            col,
            NodeKind::Box,
            LayoutStyle::row()
                .w(Sizing::Fill(1.0))
                .gap(8.0)
                .align(Align::Start, Align::Centre),
            Visual::NONE,
        );
        let k2 = k.clone();
        let open = look::boxed_button(
            w,
            row,
            LayoutStyle::row().h(Sizing::Fixed(34.0)).pad(8.0),
            OPEN,
            move |w| match web_url(&look::field_text(w, field)) {
                Ok(url) => {
                    w.set(k2.status, Arc::from(""));
                    let (root, name) = (w.rt.root(), w.rt.event_name(OPEN_IN_BROWSER));
                    w.emit(root, name, Rc::new(url));
                }
                Err(why) => w.set(k2.status, Arc::from(why)),
            },
        );
        w.set_navigates(open, true);
        let status = k.status;
        let said = w.bound_label(
            row,
            LayoutStyle::default().w(Sizing::Fill(1.0)),
            look::text(BODY, INK),
            move |w| w.get(status),
        );
        w.semantics(
            said,
            Semantics {
                role: Role::Label,
                name: Some("Link Sand status".into()),
                live: Some(Live::Polite),
                ..Default::default()
            },
        );
    })
}

/// The Image Sand's and the Link Sand's builders with their kept state made at once.
pub fn declare_image(store: &Rc<Store>, w: &mut World, item: ItemId, def: ImageDef) -> Builder {
    store.keep_image(w, item, &def);
    image(store.clone(), def)
}

pub fn declare_link(store: &Rc<Store>, w: &mut World, item: ItemId, def: LinkDef) -> Builder {
    store.keep_link(w, item, &def);
    link(store.clone(), def)
}

/// The preview of something dropped, under `parent` (the file components' chooser puts it on the canvas
/// where it was dropped): a picture — a granted file, or an address ending in a picture's
/// extension — as the old preview was, the Image Sand itself at 45 %: its title, the picture's
/// name, its status line and the picture as large as fits, every colour at [`PREVIEW_ALPHA`].
/// It takes no pointer. Nothing for anything else. The picture is fetched once, also for the
/// Image Sand placed from it.
pub fn drop_preview(w: &mut World, parent: NodeIdx, source: &str, name: &str) {
    if source.is_empty() || !(is_picture(name) || is_picture(source)) {
        return;
    }
    let fade = |c: u32| look::faded(c, PREVIEW_ALPHA);
    let col = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::column()
            .w(Sizing::Fill(1.0))
            .h(Sizing::Fill(1.0))
            .pad(12.0)
            .gap(8.0)
            .clip(),
        Visual {
            fill: fade(look::PANEL),
            ..Visual::NONE
        },
    );
    look::label(w, col, TITLE, fade(INK), IMAGE_TITLE);
    look::label(w, col, NAME, fade(INK), name);
    let size: Signal<Option<Signal<Option<[u32; 2]>>>> = w.signal(None);
    w.bound_label(
        col,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        look::text(STATUS, fade(INK)),
        move |w| match w.get(size).and_then(|s| w.get(s)) {
            Some([width, height]) => Arc::from(format!("{width} × {height} · Display only")),
            None => Arc::from(OPENING),
        },
    );
    let picture = w.image_source(
        col,
        LayoutStyle::default()
            .w(Sizing::Fill(1.0))
            .h(Sizing::Fill(1.0)),
        Visual::NONE,
        source,
        MAX_IMAGE_BYTES,
        ImageFit::Contain,
    );
    let natural = w.image_natural(picture);
    w.set(size, Some(natural));
    w.set_glyph_tint(
        picture,
        lince_content::style::rgba(PREVIEW_ALPHA, PREVIEW_ALPHA, PREVIEW_ALPHA, PREVIEW_ALPHA),
    );
    w.semantics(
        picture,
        Semantics {
            role: Role::Image,
            name: Some(format!("Preview of {name}").into()),
            ..Default::default()
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_are_known_by_their_extension() {
        assert!(
            is_picture("photo.JPG")
                && is_picture("a.b/c.webp")
                && is_picture("https://example.org/p.png?size=2#top")
        );
        assert!(
            !is_picture("notes.txt")
                && !is_picture("png")
                && !is_picture("https://example.org/page")
        );
    }

    #[test]
    fn a_links_address_is_checked() {
        assert_eq!(
            web_url(" https://example.org/a?b=1 ").as_deref(),
            Ok("https://example.org/a?b=1")
        );
        assert_eq!(
            web_url("ftp://example.org"),
            Err("Enter a valid HTTP or HTTPS URL.")
        );
        assert_eq!(
            web_url("https:///x"),
            Err("Enter a valid HTTP or HTTPS URL.")
        );
        assert_eq!(
            web_url("https://user:pw@example.org/"),
            Err("Use HTTP or HTTPS without a username or password in the URL.")
        );
        assert_eq!(
            web_url("https://example.org/a b"),
            Err("The URL is too long or contains control characters.")
        );
        assert!(
            web_url(&format!(
                "https://example.org/{}",
                "x".repeat(MAX_URL_BYTES)
            ))
            .is_err()
        );
    }
}
