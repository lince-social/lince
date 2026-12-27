use super::alloc::ArenaRange;
use crate::geom::Rect;
use crate::shell::placements::Row;
use lince_wire::Lod;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ChunkKind {
    #[default]
    Prims,
}

pub use lince_wire::gpu::{GlyphUses, chunk_flags};

#[derive(Clone, Debug, Default)]
pub struct Chunk {
    pub range: ArenaRange,
    pub kind: ChunkKind,
    pub bounds: Rect,
    pub flags: u32,
    pub glyph_uses: Option<GlyphUses>,
    pub generation: u32,
    pub band: Option<lince_wire::txn::ChunkBand>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span {
    pub view: u32,
    pub first: u32,
    pub count: u32,
    pub level: Lod,
}

#[derive(Debug, Default)]
pub struct ItemContent {
    pub row: Row,
    pub chunks: Vec<Chunk>,
    pub summary_chunk: Option<Chunk>,
    pub hide_placeholder: bool,
    pub opaque: Option<Rect>,
    pub serial: u64,
    pub spans: Vec<Span>,
    pub inner_slots: Vec<u32>,
    pub size_serial: u32,
    pub size_serial_drawn: u32,
    pub natural: Option<[f32; 2]>,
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

    pub fn drawn_level(&self, lod: Lod) -> Lod {
        match lod {
            Lod::Live if !self.chunks.is_empty() => Lod::Live,
            Lod::Live if self.hide_placeholder => Lod::Hidden,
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
    fn a_revealed_control_waits_for_its_buttons_without_flashing_a_title() {
        let mut item = ItemContent {
            hide_placeholder: true,
            ..Default::default()
        };
        assert_eq!(item.drawn_level(Lod::Live), Lod::Hidden);
        item.summary_chunk = Some(Chunk::default());
        assert_eq!(item.drawn_level(Lod::Live), Lod::Hidden);
        item.chunks.push(Chunk::default());
        assert_eq!(item.drawn_level(Lod::Live), Lod::Live);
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
