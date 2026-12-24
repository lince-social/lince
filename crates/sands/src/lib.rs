pub mod media;
pub mod overview;
pub mod sand;
pub mod settings;

use lince_content::rows::NodeIdx;
use lince_content::vocab::ItemId;
use lince_content::world::{Builder, World};
use std::rc::Rc;

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    Sand(sand::SandDef),
    Image(media::ImageDef),
    Link(media::LinkDef),
    Overview,
}

#[derive(Clone, Debug)]
pub struct Sands {
    sands: Rc<sand::Store>,
    media: Rc<media::Store>,
}

impl Sands {
    pub fn install(w: &mut World) -> Sands {
        let sands: Rc<sand::Store> = Rc::default();
        sands.follow_mode(w);
        Sands {
            sands,
            media: Rc::default(),
        }
    }

    pub fn declare(&self, w: &mut World, item: ItemId, kind: Kind) -> Builder {
        match kind {
            Kind::Sand(def) => self.sands.declare(w, item, def),
            Kind::Image(def) => media::declare_image(&self.media, w, item, def),
            Kind::Link(def) => media::declare_link(&self.media, w, item, def),
            Kind::Overview => overview::overview(),
        }
    }

    pub fn settings(&self, w: &World, item: ItemId) -> Option<Kind> {
        self.sands
            .settings(w, item)
            .map(Kind::Sand)
            .or_else(|| self.media.image_settings(w, item).map(Kind::Image))
            .or_else(|| self.media.link_settings(w, item).map(Kind::Link))
    }

    pub fn version(&self, w: &World, item: ItemId) -> Option<u64> {
        self.sands
            .version(w, item)
            .or_else(|| self.media.version(w, item))
    }

    pub fn squares(&self) -> &Rc<sand::Store> {
        &self.sands
    }

    pub fn drop_preview(&self, w: &mut World, parent: NodeIdx, source: &str, name: &str) {
        media::drop_preview(w, parent, source, name);
    }

    pub fn close(&self, w: &mut World, item: ItemId) {
        self.sands.forget(w, item);
        self.media.forget(w, item);
    }
}
