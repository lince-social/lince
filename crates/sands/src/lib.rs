//! Sands on the content core (`05q` package E): the Square, the Plain text and Editable text
//! Sands, the Image Sand and the Link Sand. Each depends on `lince-content` (and the shared
//! controls of `lince-controls`) only (`05x`).
//!
//! How each works follows the design: a Sand is
//! rows, bindings, handlers and named events (`05ah` step 2). It never runs every frame, never
//! knows where it is on the canvas, and owns nothing that outlives its scope.
//!
//! | Module | Contents |
//! | --- | --- |
//! | [`sand`] | the Square and its text areas: empty space, a button that sends its event, a click that shows or hides other Squares, hover events, static and editable text |
//! | [`media`] | the Image Sand, the Link Sand, a dropped picture's preview |
//! | [`settings`] | a Sand's own settings and its text page, as rows the workspace components' Item controls host |
//! | [`overview`] | the Overview Sand: one button that opens Overview |
//!
//! The Program installs them once ([`Sands::install`]) and declares each item with
//! [`Sands::declare`], which makes the item's kept state at once: a Square hears the event that
//! toggles it whether or not it was ever built.

pub mod media;
pub mod overview;
pub mod sand;
pub mod settings;

use lince_content::rows::NodeIdx;
use lince_content::vocab::ItemId;
use lince_content::world::{Builder, World};
use std::rc::Rc;

/// What an item of the Sands is.
#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    /// A Square with its text areas (S1–S28): the Square, the Plain text and the Editable text
    /// Sand differ only in their starting settings.
    Sand(sand::SandDef),
    /// The Image Sand (M1–M9).
    Image(media::ImageDef),
    /// The Link Sand (M20–M25).
    Link(media::LinkDef),
    /// The Overview Sand: one button that opens Overview ([`overview`]).
    Overview,
}

/// The installed Sands and the state they keep apart from their rows.
#[derive(Clone, Debug)]
pub struct Sands {
    sands: Rc<sand::Store>,
    media: Rc<media::Store>,
}

impl Sands {
    /// Installs the Sands into Content's state.
    pub fn install(w: &mut World) -> Sands {
        let sands: Rc<sand::Store> = Rc::default();
        sands.follow_mode(w);
        Sands {
            sands,
            media: Rc::default(),
        }
    }

    /// Declares `item` as a Sand of `kind`: what it keeps is made now, and its builder given.
    pub fn declare(&self, w: &mut World, item: ItemId, kind: Kind) -> Builder {
        match kind {
            Kind::Sand(def) => self.sands.declare(w, item, def),
            Kind::Image(def) => media::declare_image(&self.media, w, item, def),
            Kind::Link(def) => media::declare_link(&self.media, w, item, def),
            Kind::Overview => overview::overview(),
        }
    }

    /// What item `item` saves with the workspace, when it is a Sand with kept state.
    pub fn settings(&self, w: &World, item: ItemId) -> Option<Kind> {
        self.sands
            .settings(w, item)
            .map(Kind::Sand)
            .or_else(|| self.media.image_settings(w, item).map(Kind::Image))
            .or_else(|| self.media.link_settings(w, item).map(Kind::Link))
    }

    /// How many times what `item` saves has changed: the Program reads [`Sands::settings`] again
    /// only when this moved.
    pub fn version(&self, w: &World, item: ItemId) -> Option<u64> {
        self.sands
            .version(w, item)
            .or_else(|| self.media.version(w, item))
    }

    /// The Squares' kept settings, for the Sand's settings panel and the text page: read with
    /// [`sand::Store::settings`], changed with [`sand::Store::change`] and [`sand::Store::reset`].
    pub fn squares(&self) -> &Rc<sand::Store> {
        &self.sands
    }

    /// The preview of something dropped, built under `parent` (see [`media::drop_preview`]).
    pub fn drop_preview(&self, w: &mut World, parent: NodeIdx, source: &str, name: &str) {
        media::drop_preview(w, parent, source, name);
    }

    /// An item was closed: its kept state goes. The Program then removes the item.
    pub fn close(&self, w: &mut World, item: ItemId) {
        self.sands.forget(w, item);
        self.media.forget(w, item);
    }
}
