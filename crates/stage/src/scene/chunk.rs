//! Chunks and item contents (design: `04c` C2.1 `Chunk`, `02d` §9.1 `ItemContent`).
//!
//! A chunk is the unit of replacement and of drawing: one arena range of immutable prims. An
//! item's content is a list of chunks plus, for the Summary level, one summary chunk.

use super::alloc::ArenaRange;
use crate::geom::Rect;
use crate::shell::placements::Row;
use lince_wire::Lod;

/// What a chunk is. Meshes and pass breaks arrive with later packages.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ChunkKind {
    #[default]
    Prims,
}

pub use lince_wire::gpu::{GlyphUses, chunk_flags};

/// Unit of replacement and of drawing.
#[derive(Clone, Debug, Default)]
pub struct Chunk {
    pub range: ArenaRange,
    pub kind: ChunkKind,
    /// Item-local, including shadow extents.
    pub bounds: Rect,
    pub flags: u32,
    pub glyph_uses: Option<GlyphUses>,
    pub generation: u32,
    /// Bounds for a single-clip live chunk, discarded on any replacement.
    pub band: Option<lince_wire::txn::ChunkBand>,
}

/// Where an item's commands sit in a view's draw list: lets a chunk replacement patch its
/// command in O(1) (C4 "Patching").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span {
    pub view: u32,
    pub first: u32,
    pub count: u32,
    /// Level the item was drawn at when the list was built.
    pub level: Lod,
}

/// Native content of one placement, as the Stage holds it.
#[derive(Debug, Default)]
pub struct ItemContent {
    /// The placement that presents it.
    pub row: Row,
    /// Live chunks, in paint order.
    pub chunks: Vec<Chunk>,
    /// Frame plus title, drawn at the Summary level (C3).
    pub summary_chunk: Option<Chunk>,
    /// Item-local rectangle the content covers opaquely, if any.
    pub opaque: Option<Rect>,
    /// Bumps on every applied update.
    pub serial: u64,
    /// One entry per view whose draw list holds commands of this item.
    pub spans: Vec<Span>,
    /// Inner slots Content allocated for this item (released with it).
    pub inner_slots: Vec<u32>,
    /// Serial of the newest `Configure` sent for the item.
    pub size_serial: u32,
    /// The `Configure` serial the drawn content was laid out for.
    pub size_serial_drawn: u32,
    /// Natural size Content reported, logical px.
    pub natural: Option<[f32; 2]>,
    /// Its two newest hit maps with their Content turns (C12.3).
    pub hits: crate::input::hits::ItemHits,
}

impl ItemContent {
    pub fn span_for(&self, view: u32) -> Option<Span> {
        self.spans.iter().copied().find(|s| s.view == view)
    }

    pub fn set_span(&mut self, span: Span) {
        match self.spans.iter_mut().find(|s| s.view == span.view) {
            Some(s) => *s = span,
            None => self.spans.push(span),
        }
    }

    pub fn clear_span(&mut self, view: u32) {
        self.spans.retain(|s| s.view != view);
    }

    /// The level an item can actually be drawn at, given what content has arrived (C3):
    /// Live only when its Live chunks exist, Summary only when its summary chunk exists.
    pub fn drawn_level(&self, lod: Lod) -> Lod {
        match lod {
            Lod::Live if !self.chunks.is_empty() => Lod::Live,
            Lod::Live | Lod::Summary if self.summary_chunk.is_some() => Lod::Summary,
            Lod::Hidden => Lod::Hidden,
            _ => Lod::Proxy,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drawn_level_waits_for_content() {
        let mut item = ItemContent::default();
        assert_eq!(item.drawn_level(Lod::Live), Lod::Proxy);
        assert_eq!(item.drawn_level(Lod::Summary), Lod::Proxy);
        item.summary_chunk = Some(Chunk::default());
        assert_eq!(item.drawn_level(Lod::Summary), Lod::Summary);
        assert_eq!(
            item.drawn_level(Lod::Live),
            Lod::Summary,
            "Live chunks have not arrived: Summary until then"
        );
        item.chunks.push(Chunk::default());
        assert_eq!(item.drawn_level(Lod::Live), Lod::Live);
        assert_eq!(item.drawn_level(Lod::Proxy), Lod::Proxy);
        assert_eq!(item.drawn_level(Lod::Hidden), Lod::Hidden);
    }

    #[test]
    fn spans_are_per_view() {
        let mut item = ItemContent::default();
        item.set_span(Span {
            view: 0,
            first: 5,
            count: 1,
            level: Lod::Summary,
        });
        item.set_span(Span {
            view: 2,
            first: 9,
            count: 3,
            level: Lod::Live,
        });
        item.set_span(Span {
            view: 0,
            first: 6,
            count: 1,
            level: Lod::Summary,
        });
        assert_eq!(item.spans.len(), 2);
        assert_eq!(item.span_for(0).unwrap().first, 6);
        item.clear_span(0);
        assert!(item.span_for(0).is_none() && item.span_for(2).is_some());
    }
}
