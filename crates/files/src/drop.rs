//! What a drop becomes (`05d` §11): a file, a link or a text brought onto
//! the canvas from outside — or a file dragged out of the file explorer — and the chooser that
//! asks how to show it.
//!
//! The chooser is an ordinary element pinned to the screen, declared when something is dropped and
//! removed with the choice. It names what was dropped, says what can show it (by the file's
//! extension; nothing is opened to find out) and, on a choice, sends [`PLACE_DROPPED`]: the
//! Program places the element. A dropped file is a grant for reading (`05u` #40): the chooser
//! and what it places hold the grant's place, never a path. Dropped text is placed at once as an
//! editable text Sand.
//!
//! The Image Sand and the Link Sand are the Sands' (`lince-sands`), hosted through
//! `lince_component_hosts::DroppedSands`: with it installed the chooser offers them, and a dropped
//! picture shows on the canvas where it was dropped as the old one did, faded to 45 % and taking no
//! pointer, until the choice; without it, the chooser says they are not available. What is placed
//! goes where it was dropped ([`PlaceDropped::at`]).
//!
//! As the old chooser, it shows while another program's drag goes on, titled "Release to choose a
//! Sand" and taking no pointer ([`hovering`]); and it is at most 85 % of the screen's height,
//! scrolling past that.

use lince_content::reactive::RtExt;
use lince_content::rows::{NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{Dir, LayoutStyle, Overflow, Sizing, Visual};
use lince_content::vocab::{CoverRect, ItemId, Pose, ScreenPin, Visible, layer};
use lince_content::world::{BodyHit, Builder, DeclareAt, World};
use lince_controls::look::{self, BODY, INK, SMALL};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

/// The chooser's stored title, its width and where it is pinned (ED3).
pub const TITLE: &str = "Choose a Sand";
pub const WIDTH: f32 = 440.0;
pub const PIN: ScreenPin = ScreenPin {
    anchor: [0.0, 0.0],
    offset: [16.0, 16.0],
    scale: 1.0,
};
/// Its title while another program's drag goes on (the old `hovering` panel's).
pub const RELEASE: &str = "Release to choose a Sand";
/// The most of the screen it takes: 90 % of the width, 85 % of the height (the old panel's).
pub const MAX_W: f32 = 0.9;
pub const MAX_H: f32 = 0.85;
/// A dropped picture's preview on the canvas: the Image Sand's size (`lince-sands`'
/// `IMAGE_SIZE`), at the old preview's 45 % (of 255).
pub const PREVIEW_SIZE: [f32; 2] = [520.0, 420.0];
pub const PREVIEW_ALPHA: u8 = 115;
pub const PREVIEW_TITLE: &str = "Dropped picture";
/// The longest dropped text and the longest link (ED10, ED11).
pub const MAX_TEXT_BYTES: usize = 16 * 1024;
pub const MAX_LINK_BYTES: usize = 16_384;
/// The most characters of a text file an editable text Sand takes (ED8).
pub const MAX_SAND_CHARS: usize = 4096;
pub const BUSY: &str = "Finish or cancel the current file choice before dropping another file.";

/// The named event the chooser sends from the root with the user's choice, carrying a
/// [`PlaceDropped`]: the Program places the element.
pub const PLACE_DROPPED: &str = "place-dropped";

/// What was dropped.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Dropped {
    /// A file, by its grant's place, and its name.
    File {
        place: Arc<str>,
        name: Arc<str>,
    },
    /// An HTTP(S) address.
    Link(Arc<str>),
    Text(Arc<str>),
}

impl Dropped {
    /// What the chooser calls it.
    pub fn name(&self) -> Arc<str> {
        match self {
            Dropped::File { name, .. } => name.clone(),
            Dropped::Link(url) => url.clone(),
            Dropped::Text(_) => Arc::from("Text"),
        }
    }
}

/// What can show a dropped file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    Image,
    Document,
    Model,
    Text,
}

impl Shape {
    pub fn name(self) -> &'static str {
        match self {
            Shape::Image => "Image Sand",
            Shape::Document => "Document Viewer Castle",
            Shape::Model => "3D model",
            Shape::Text => "Plain text Sand",
        }
    }

    /// What the chooser says of the shape (ED6).
    pub fn explanation(self) -> &'static str {
        match self {
            Shape::Image => {
                "Image Sand · PNG, JPEG, GIF and WebP. Display only; no Record is created."
            }
            Shape::Document => {
                "Document Viewer Castle · PDF and EPUB, starting at the first page or chapter. Display only; no Record is created."
            }
            Shape::Model => "3D model · glTF 2.0, GLB or .gcloud. No Record is created.",
            Shape::Text => {
                "Choose plain or editable text. An editable text Sand takes up to 4096 characters. HTML and code are displayed as text. No Record is created."
            }
        }
    }

    /// Why the shape cannot be placed, when it cannot: its element is another component family's.
    /// `sands`: the Sands are installed (`lince_component_hosts::DroppedSands`), `models`: so is the
    /// import of a dropped 3D model (`lince_component_hosts::DroppedModels`).
    pub fn unavailable(self, sands: bool, models: bool) -> Option<&'static str> {
        match self {
            Shape::Image if !sands => Some("The Image Sand is not available here yet."),
            Shape::Model if !models => {
                Some("Importing a 3D model by a drop is not available here yet.")
            }
            _ => None,
        }
    }
}

/// What shows a file of this name, by its extension (ED5), or why nothing does.
pub fn shape(name: &str) -> Result<Shape, String> {
    let extension = name
        .rsplit_once('.')
        .map_or("", |(_, e)| e)
        .to_ascii_lowercase();
    match extension.as_str() {
        "png" | "jpg" | "jpeg" | "gif" | "webp" => Ok(Shape::Image),
        "pdf" | "epub" => Ok(Shape::Document),
        "glb" | "gltf" | "gcloud" => Ok(Shape::Model),
        "txt" | "md" | "csv" | "json" | "toml" | "yaml" | "yml" | "rs" | "css" | "html" | "js" | "ts" | "wgsl" => Ok(Shape::Text),
        "svg" => Err("SVG has no file viewer here. Export PNG or JPEG for the Image Sand.".into()),
        "obj" | "fbx" | "stl" | "blend" => Err("The 3D importer accepts glTF 2.0 and GLB. Export this model as glTF or GLB.".into()),
        "ply" => Err("Convert Gaussian PLY to .gcloud with Lince’s Gaussian converter before importing.".into()),
        "doc" | "docx" | "odt" | "mobi" | "azw" | "azw3" => Err("The Document Viewer accepts PDF and EPUB. Export this document to PDF or EPUB.".into()),
        "mp3" | "mp4" | "wav" | "ogg" | "webm" | "flac" | "mov" => Err("There is no standalone audio or video file player yet. The recorder does not open media files.".into()),
        "lingua" => Err("Dropping a .lingua file does not import Records. Use the explicit Record import or sync workflow.".into()),
        _ => Err(format!("No Sand accepts {}. Supported: PNG, JPEG, GIF, WebP, PDF, EPUB, GLB, glTF, .gcloud and small text files.", if extension.is_empty() { "this file format".to_owned() } else { format!(".{extension}") })),
    }
}

/// The extension of a dropped picture, document or model named only by its type (ED5).
pub fn mime_extension(mime: &str) -> Option<&'static str> {
    match mime.split(';').next()?.trim().to_ascii_lowercase().as_str() {
        "image/png" => Some("png"),
        "image/jpeg" => Some("jpg"),
        "image/gif" => Some("gif"),
        "image/webp" => Some("webp"),
        "application/pdf" => Some("pdf"),
        "application/epub+zip" => Some("epub"),
        "model/gltf-binary" => Some("glb"),
        "model/gltf+json" => Some("gltf"),
        "text/plain" => Some("txt"),
        _ => None,
    }
}

/// A dropped address (ED11): HTTP or HTTPS, with a host and without credentials, at most 16,384
/// bytes.
pub fn link(text: &str) -> Result<Arc<str>, &'static str> {
    let t = text.trim();
    if t.is_empty() || t.len() > MAX_LINK_BYTES || t.contains(['\0', ' ', '\n', '\r']) {
        return Err("The dropped URI exceeds the supported bounds.");
    }
    let rest = t
        .strip_prefix("https://")
        .or_else(|| t.strip_prefix("http://"))
        .ok_or("Drop a local file or an HTTP(S) link.")?;
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    if host.is_empty() || host.contains('@') {
        return Err("Drop a local file or an HTTP(S) link without credentials.");
    }
    Ok(Arc::from(t))
}

/// Dropped text as it is taken (ED10): not empty, at most 16 KiB.
pub fn text(dropped: &str) -> Result<Arc<str>, &'static str> {
    if dropped.is_empty() || dropped.len() > MAX_TEXT_BYTES || dropped.contains('\0') {
        return Err("Drop nonempty UTF-8 text of at most 16 KiB.");
    }
    Ok(Arc::from(dropped))
}

/// How the user chose to show what was dropped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    /// As the element its extension names.
    Show(Shape),
    /// As an editable text Sand: a text file's first 4,096 characters, a dropped text, or a
    /// link's address.
    EditableText,
    /// A dropped address as a Link Sand: the address, with "Open in browser".
    Link,
    /// A `.ailuros` file as an engineering project: the Ailuros Project Castle is placed over its
    /// granted place and validates the bytes before anything opens.
    Project,
}

/// The suffix of a portable engineering project, which offers the project opener.
pub const PROJECT_SUFFIX: &str = ".ailuros";

/// Whether a file named `name` is offered the project opener before any generic editor: its name
/// ends in [`PROJECT_SUFFIX`], whatever case it is in. One rule for every route (the explorer's
/// Open, an embedding Castle's explorer, a drop). It decides nothing about the bytes: the opener's
/// bounded reader validates them, and the same file still opens as text.
pub fn is_project(name: &str) -> bool {
    name.to_ascii_lowercase().ends_with(PROJECT_SUFFIX)
}

/// What the chooser says of a dropped project.
pub const PROJECT_EXPLANATION: &str = "Ailuros project · a portable .ailuros archive. The bounded reader validates it before anything opens; saving needs a separate write grant.";

/// What [`PLACE_DROPPED`] carries.
#[derive(Clone, Debug, PartialEq)]
pub struct PlaceDropped {
    pub what: Dropped,
    pub choice: Choice,
    /// Where it was dropped, in the world of the canvas; `None`: the centre of the view.
    pub at: Option<[f64; 2]>,
}

/// One button of the chooser: its caption and what it chooses.
pub type Offer = (String, Choice);

/// What the chooser says and offers for `what` (ED4–ED9): a line about it, and its choices.
/// `sands`, `models`: whether the Sands and the model import are installed
/// ([`Shape::unavailable`]).
pub fn offers(what: &Dropped, sands: bool, models: bool) -> (String, Vec<Offer>) {
    match what {
        Dropped::File { place, name } if place.is_empty() => (
            format!(
                "{} What was dropped came as data, without a file: drop the file itself.",
                shape(name).map_or_else(|why| why, |s| s.explanation().to_string())
            ),
            Vec::new(),
        ),
        // The suffix offers the project opener first; it decides nothing, since the bytes are
        // validated only when the project opens, and the same file still opens as text.
        Dropped::File { name, .. } if is_project(name) => (
            PROJECT_EXPLANATION.into(),
            vec![
                ("Open as Ailuros project".into(), Choice::Project),
                (
                    "Display as plain text in the code editor".into(),
                    Choice::Show(Shape::Text),
                ),
            ],
        ),
        Dropped::File { name, .. } => match shape(name) {
            Ok(s) => match s.unavailable(sands, models) {
                Some(why) => (format!("{} {why}", s.explanation()), Vec::new()),
                None => {
                    let mut offers = vec![(
                        format!(
                            "Display as {}",
                            if s == Shape::Text {
                                "plain text in the code editor"
                            } else {
                                s.name()
                            }
                        ),
                        Choice::Show(s),
                    )];
                    if s == Shape::Text {
                        offers.push(("Use editable text Sand".into(), Choice::EditableText));
                    }
                    (s.explanation().into(), offers)
                }
            },
            Err(why) => (why, Vec::new()),
        },
        Dropped::Link(url) => {
            let path = url
                .split(['?', '#'])
                .next()
                .unwrap_or(url)
                .to_ascii_lowercase();
            let mut offers = Vec::new();
            if path.ends_with(".pdf") || path.ends_with(".epub") {
                offers.push((
                    format!("Display as {}", Shape::Document.name()),
                    Choice::Show(Shape::Document),
                ));
            }
            if sands && shape(&path) == Ok(Shape::Image) {
                offers.push((
                    format!("Display as {}", Shape::Image.name()),
                    Choice::Show(Shape::Image),
                ));
            }
            if sands {
                offers.push(("Use Link Sand".into(), Choice::Link));
            }
            offers.push((
                "Keep the address as an editable text Sand".into(),
                Choice::EditableText,
            ));
            let says = if sands {
                "A link. Web pages have no embedded viewer: a Link Sand keeps the address and opens it in your browser."
            } else {
                "A link. Web pages have no embedded viewer; the Link Sand is not available here yet."
            };
            (says.into(), offers)
        }
        Dropped::Text(_) => (
            "Text.".into(),
            vec![("Use editable text Sand".into(), Choice::EditableText)],
        ),
    }
}

/// The chooser's state: one choice at a time (ED12).
#[derive(Default)]
pub struct Chooser {
    item: Cell<Option<ItemId>>,
    what: RefCell<Option<Dropped>>,
    /// Where it was dropped.
    at: Cell<Option<[f64; 2]>>,
    /// The chooser shows only that something is being dragged ([`hovering`]).
    hovering: Cell<bool>,
    /// The dropped picture's faded preview on the canvas.
    preview: Cell<Option<ItemId>>,
}

impl std::fmt::Debug for Chooser {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("drop::Chooser")
            .field("open", &self.item.get().is_some())
            .finish()
    }
}

fn send(w: &mut World, what: Dropped, choice: Choice, at: Option<[f64; 2]>) {
    let (root, name) = (w.rt.root(), w.rt.event_name(PLACE_DROPPED));
    w.emit(root, name, Rc::new(PlaceDropped { what, choice, at }));
}

/// Something was dropped on the canvas `workspace` shows (ED1–ED3): dropped text is placed at
/// once; a file or a link opens the chooser. Refused while a choice is open. `at`: where it was
/// dropped, in the world of the canvas, when that is known.
pub fn dropped(
    w: &mut World,
    st: &Rc<Chooser>,
    workspace: u8,
    what: Dropped,
    at: Option<[f64; 2]>,
) -> Result<(), &'static str> {
    if st.hovering.get() {
        close(w, st);
    }
    if st.item.get().is_some() {
        return Err(BUSY);
    }
    if matches!(what, Dropped::Text(_)) {
        send(w, what, Choice::EditableText, at);
        return Ok(());
    }
    st.at.set(at);
    if let Some(at) = at {
        preview(w, st, workspace, &what, at);
    }
    *st.what.borrow_mut() = Some(what);
    open(w, st, workspace);
    if let Some(item) = st.item.get() {
        w.report_operation(item, "open the file chooser");
    }
    Ok(())
}

/// Another program's drag started (`on`) or ended over the canvas `workspace` shows: while it goes
/// on and no choice is open, the chooser says "Release to choose a Sand" and takes no pointer, as
/// the old one did while a file hovered over its window. A drop then opens the choice.
pub fn hovering(w: &mut World, st: &Rc<Chooser>, workspace: u8, on: bool) {
    if on && st.item.get().is_none() {
        st.hovering.set(true);
        open(w, st, workspace);
    } else if !on && st.hovering.get() {
        close(w, st);
    }
}

/// Declares the chooser's element: over the whole output, the panel at its top-left.
fn open(w: &mut World, st: &Rc<Chooser>, workspace: u8) {
    let item = w
        .alloc_item()
        .unwrap_or_else(lince_controls::screen::next_item);
    st.item.set(Some(item));
    w.declare(
        item,
        TITLE,
        chooser(st.clone()),
        DeclareAt {
            workspace,
            pose: Pose::flat(0.0, 0.0),
            size: [WIDTH, 220.0],
            layer: layer::PANEL,
        },
    );
    w.fill(item, Some(CoverRect::Output));
    w.set_visible(item, Visible::Shown(true));
    w.build_item(item);
}

/// A dropped picture's preview on the canvas where it was dropped (`at`, in its world), as the old
/// chooser showed one: the Sands' picture, faded to 45 %, taking no pointer, gone with the choice.
/// Nothing for anything else, or without the Sands.
fn preview(w: &mut World, st: &Chooser, workspace: u8, what: &Dropped, at: [f64; 2]) {
    let (source, name) = match what {
        Dropped::File { place, name } if !place.is_empty() && shape(name) == Ok(Shape::Image) => {
            (place.clone(), name.clone())
        }
        Dropped::Link(url)
            if shape(url.split(['?', '#']).next().unwrap_or(url)) == Ok(Shape::Image) =>
        {
            (url.clone(), url.clone())
        }
        _ => return,
    };
    let Some(sands) = w.ext::<lince_component_hosts::DroppedSands>() else {
        return;
    };
    let item = w
        .alloc_item()
        .unwrap_or_else(lince_controls::screen::next_item);
    st.preview.set(Some(item));
    let builder: Builder = Rc::new(move |w: &mut World, item: ItemId, root: NodeIdx| {
        if let Some(it) = w.items.get_mut(&item) {
            it.body = BodyHit::None;
        }
        w.set_layout(
            root,
            LayoutStyle::column()
                .w(Sizing::Fill(1.0))
                .h(Sizing::Fill(1.0)),
        );
        let a = PREVIEW_ALPHA;
        w.set_visual(
            root,
            Visual {
                fill: look::faded(look::SAND_FILL, a),
                border: look::SAND_BORDER,
                border_colour: look::faded(look::SAND_EDGE, a),
                radius: look::SAND_RADIUS,
                shadow: None,
            },
        );
        (sands.0)(w, root, &source, &name);
    });
    w.declare(
        item,
        PREVIEW_TITLE,
        builder,
        DeclareAt {
            workspace,
            pose: Pose::flat(at[0], at[1]),
            size: PREVIEW_SIZE,
            layer: 0,
        },
    );
    w.set_inert(item);
    w.build_item(item);
}

/// Closes the chooser (a choice, Cancel, Escape, the drag ending): its element goes, and the
/// dropped picture's preview with it.
pub fn close(w: &mut World, st: &Chooser) {
    *st.what.borrow_mut() = None;
    st.hovering.set(false);
    if let Some(item) = st.preview.take() {
        w.remove_item(item);
    }
    let Some(item) = st.item.take() else { return };
    w.dismiss(item);
    w.remove_item(item);
}

/// A choice's button: the old Castle button the chooser used (`castle_feed::button`): padding
/// 8 × 4, at least 30 high, the 14 px label from its left; the chooser's column stretches it
/// across, as Bevy's column did.
fn choice_button(
    w: &mut World,
    parent: NodeIdx,
    caption: &str,
    f: impl Fn(&mut World) + 'static,
) -> NodeIdx {
    let b = w.label(
        parent,
        LayoutStyle::default()
            .pad_xy(look::BUTTON_PAD[0], 4.0)
            .min_h(look::BUTTON_MIN_H),
        look::text(BODY, INK),
        caption,
    );
    w.set_visual(b, look::button_visual());
    look::make_button(w, b, Some(caption.into()), f);
    b
}

/// The card's layout over an output of `size`: 440 wide at most 90 % of it, at most 85 % of its
/// height, at the old panel's place (16, 16).
fn card_layout(size: [f32; 2]) -> LayoutStyle {
    let max_h = if size[1] > 0.0 {
        size[1] * MAX_H
    } else {
        f32::INFINITY
    };
    let width = if size[0] > 0.0 {
        WIDTH.min(size[0] * MAX_W)
    } else {
        WIDTH
    };
    LayoutStyle {
        free_pos: PIN.offset,
        max: [f32::INFINITY, max_h],
        overflow: [Overflow::Clip, Overflow::Scroll],
        ..look::column_layout()
            .w(Sizing::Fixed(width))
            .h(Sizing::Fit)
            .pad(14.0)
            .gap(8.0)
    }
}

/// The chooser's builder: what was dropped, what can show it, the choices and Cancel; as tall as
/// what it says, scrolling past 85 % of the screen. While a drag goes on, only its title.
fn chooser(st: Rc<Chooser>) -> Builder {
    Rc::new(move |w: &mut World, item: ItemId, root: NodeIdx| {
        if let Some(it) = w.items.get_mut(&item) {
            it.body = BodyHit::None;
        }
        w.set_layout(
            root,
            LayoutStyle {
                dir: Dir::Free,
                ..LayoutStyle::default()
            }
            .w(Sizing::Fill(1.0))
            .h(Sizing::Fill(1.0)),
        );
        let size = w.untrack(|w| w.item_size(item));
        let card = w.node(
            root,
            NodeKind::Scroll,
            card_layout(size),
            look::castle_visual(),
        );
        w.effect(move |w| {
            let l = card_layout(w.item_size(item));
            w.untrack(|w| w.set_layout(card, l));
        });
        w.semantics(
            card,
            Semantics {
                role: Role::Dialog,
                name: Some(TITLE.into()),
                ..Default::default()
            },
        );
        if st.hovering.get() {
            let title = w.label(card, LayoutStyle::default(), look::text(22.0, INK), RELEASE);
            w.semantics(
                title,
                Semantics {
                    role: Role::Label,
                    name: Some(RELEASE.into()),
                    ..Default::default()
                },
            );
            return;
        }
        look::block_input(w, card);
        let Some(what) = st.what.borrow().clone() else {
            return;
        };
        let title = w.label(card, LayoutStyle::default(), look::text(22.0, INK), TITLE);
        w.semantics(
            title,
            Semantics {
                role: Role::Label,
                name: Some(TITLE.into()),
                ..Default::default()
            },
        );
        look::paragraph(w, card, BODY, INK, &crate::explorer::cut(&what.name(), 160));
        let sands = w.ext::<lince_component_hosts::DroppedSands>();
        let models = w.ext::<lince_component_hosts::DroppedModels>().is_some();
        let (says, offers) = offers(&what, sands.is_some(), models);
        look::paragraph(w, card, SMALL, INK, &says);
        let mut first = None;
        for (caption, choice) in offers {
            let (s, what) = (st.clone(), what.clone());
            let b = choice_button(w, card, &caption, move |w| {
                let at = s.at.get();
                close(w, &s);
                send(w, what.clone(), choice, at);
            });
            first.get_or_insert(b);
        }
        let s = st.clone();
        let cancel = choice_button(w, card, look::tr(look::Tr::Cancel), move |w| {
            close(w, &s);
            w.report_operation(0, "cancel the file chooser");
        });
        let s = st.clone();
        lince_controls::popup::escape_closes(
            w,
            card,
            Rc::new(move |w: &mut World| {
                close(w, &s);
                w.report_operation(0, "cancel the file chooser");
            }),
        );
        w.set_focus(Some(first.unwrap_or(cancel)));
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_files_extension_says_what_shows_it() {
        assert_eq!(shape("photo.JPG"), Ok(Shape::Image));
        assert_eq!(shape("a.b/book.epub"), Ok(Shape::Document));
        assert_eq!(shape("room.glb"), Ok(Shape::Model));
        assert_eq!(shape("notes.md"), Ok(Shape::Text));
        assert!(shape("drawing.svg").is_err_and(|e| e.starts_with("SVG has no file viewer")));
        assert!(shape("clip.mp4").is_err());
        assert_eq!(shape("README"), Err("No Sand accepts this file format. Supported: PNG, JPEG, GIF, WebP, PDF, EPUB, GLB, glTF, .gcloud and small text files.".into()));
        assert_eq!(shape("x.zip").unwrap_err().split('.').nth(1), Some("zip"));
        assert_eq!(
            (
                mime_extension("image/png"),
                mime_extension("text/plain; charset=utf-8"),
                mime_extension("video/mp4")
            ),
            (Some("png"), Some("txt"), None)
        );
    }

    #[test]
    fn the_chooser_takes_at_most_85_percent_of_the_screens_height_and_90_of_its_width() {
        let l = card_layout([1920.0, 1080.0]);
        assert_eq!(
            (l.size[0], l.max[1], l.free_pos, l.overflow[1]),
            (Sizing::Fixed(WIDTH), 918.0, [16.0, 16.0], Overflow::Scroll)
        );
        assert_eq!(card_layout([400.0, 300.0]).size[0], Sizing::Fixed(360.0));
    }

    #[test]
    fn links_and_text_are_checked() {
        assert_eq!(
            link(" https://example.org/a.pdf ").as_deref(),
            Ok("https://example.org/a.pdf")
        );
        assert_eq!(
            link("ftp://example.org/a"),
            Err("Drop a local file or an HTTP(S) link.")
        );
        assert_eq!(
            link("https://user:pw@example.org/"),
            Err("Drop a local file or an HTTP(S) link without credentials.")
        );
        assert_eq!(
            link("https:///x"),
            Err("Drop a local file or an HTTP(S) link without credentials.")
        );
        assert!(link("").is_err());
        assert!(
            text("hello").is_ok()
                && text("").is_err()
                && text(&"x".repeat(MAX_TEXT_BYTES + 1)).is_err()
        );
    }

    /// A dropped `.ailuros` is offered as a project before the generic editor, whatever case its
    /// suffix is in; dropped as data without a file it is offered nothing, and a name that only
    /// contains the suffix is not a project.
    #[test]
    fn a_dropped_project_is_offered_the_project_opener_first() {
        let file = |place: &str, name: &str| Dropped::File {
            place: place.into(),
            name: name.into(),
        };
        let granted = "file:0123456789abcdef0123456789abcdef";
        for name in ["Head.ailuros", "HEAD.AILUROS"] {
            let (says, o) = offers(&file(granted, name), false, false);
            assert_eq!(says, PROJECT_EXPLANATION);
            assert_eq!(
                o.iter().map(|(_, c)| *c).collect::<Vec<_>>(),
                [Choice::Project, Choice::Show(Shape::Text)]
            );
            assert_eq!(o[0].0, "Open as Ailuros project");
        }
        let (_, o) = offers(&file("", "Head.ailuros"), false, false);
        assert!(o.is_empty(), "data without a file opens nothing");
        let (_, o) = offers(&file(granted, "Head.ailuros.txt"), false, false);
        assert_eq!(
            o.iter().map(|(_, c)| *c).collect::<Vec<_>>(),
            [Choice::Show(Shape::Text), Choice::EditableText]
        );
    }

    #[test]
    fn the_chooser_offers_what_can_be_placed() {
        let file = |name: &str| Dropped::File {
            place: "file:0123456789abcdef0123456789abcdef".into(),
            name: name.into(),
        };
        let (_, o) = offers(&file("book.pdf"), false, false);
        assert_eq!(
            o,
            vec![(
                "Display as Document Viewer Castle".to_string(),
                Choice::Show(Shape::Document)
            )]
        );
        let (_, o) = offers(&file("notes.txt"), false, false);
        assert_eq!(
            o.iter().map(|(_, c)| *c).collect::<Vec<_>>(),
            [Choice::Show(Shape::Text), Choice::EditableText]
        );
        let (says, o) = offers(&file("photo.png"), false, false);
        assert!(
            o.is_empty() && says.ends_with("not available here yet."),
            "{says}"
        );
        let (_, o) = offers(&file("photo.png"), true, false);
        assert_eq!(
            o,
            vec![(
                "Display as Image Sand".to_string(),
                Choice::Show(Shape::Image)
            )]
        );
        let (says, o) = offers(&file("room.glb"), true, false);
        assert!(
            o.is_empty() && says.ends_with("not available here yet."),
            "{says}"
        );
        let (_, o) = offers(&file("room.glb"), true, true);
        assert_eq!(
            o.iter().map(|(_, c)| *c).collect::<Vec<_>>(),
            [Choice::Show(Shape::Model)]
        );
        let (says, o) = offers(&file("clip.mov"), true, true);
        assert!(o.is_empty() && says.contains("no standalone audio or video"));
        let (_, o) = offers(
            &Dropped::Link("https://example.org/paper.PDF?x=1".into()),
            false,
            false,
        );
        assert_eq!(
            o.iter().map(|(_, c)| *c).collect::<Vec<_>>(),
            [Choice::Show(Shape::Document), Choice::EditableText]
        );
        let (_, o) = offers(&Dropped::Link("https://example.org/".into()), false, false);
        assert_eq!(
            o.iter().map(|(_, c)| *c).collect::<Vec<_>>(),
            [Choice::EditableText]
        );
        let (_, o) = offers(&Dropped::Link("https://example.org/".into()), true, false);
        assert_eq!(
            o.iter().map(|(_, c)| *c).collect::<Vec<_>>(),
            [Choice::Link, Choice::EditableText]
        );
        let (_, o) = offers(
            &Dropped::Link("https://example.org/cat.JPEG#x".into()),
            true,
            false,
        );
        assert_eq!(
            o.iter().map(|(_, c)| *c).collect::<Vec<_>>(),
            [
                Choice::Show(Shape::Image),
                Choice::Link,
                Choice::EditableText
            ]
        );
    }
}
