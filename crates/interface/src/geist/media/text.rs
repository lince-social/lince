//! Raster one short caption on the media worker. The mask belongs to this
//! call, like the text itself. No text is posted to Content, persisted or
//! passed across a renderer boundary independently of its frame.
use lince_stage::text::{
    font::ui_font_db,
    raster::{GlyphReq, RasterRequest, Rasterizer},
    shape::{ShapedLine, Shaper},
};

pub(super) struct Captions {
    shaper: Shaper,
    raster: Rasterizer,
    line: ShapedLine,
}

impl Captions {
    pub(super) fn new() -> Result<Self, String> {
        Ok(Self {
            shaper: Shaper::new(ui_font_db()?)?,
            raster: Rasterizer::new(),
            line: ShapedLine::default(),
        })
    }

    pub(super) fn draw(&mut self, image: &mut [u8], size: [u32; 2], text: &str) {
        let [width, height] = size;
        if text.is_empty() || text.len() > 256 || height < 8 || width < 8 { return; }
        let font_px = (height / 24).clamp(8, 48);
        self.shaper.shape_line(text, 0, font_px as f32, &mut self.line);
        let glyphs = self.line.glyphs.iter().enumerate().map(|(i, glyph)| GlyphReq {
            gid: glyph.gid, g_local: i as u32,
        }).collect();
        let done = self.raster.raster(self.shaper.db(), &RasterRequest {
            glyphs, face: 0, ppem_64: font_px * 64, bins: 1, hinted: true, ..Default::default()
        });
        let top = height.saturating_sub(self.line.height.ceil() as u32 + 2);
        let stride = width as usize * 4;
        let used = (self.line.width.ceil() as usize + 4).min(width as usize) * 4;
        for row in image.chunks_exact_mut(stride).skip(top as usize) {
            for rgba in row[..used].chunks_exact_mut(4) {
                rgba.copy_from_slice(&[0, 0, 0, 255]);
            }
        }
        for bitmap in &done.images {
            let Some(glyph) = self.line.glyphs.get(bitmap.g_local as usize) else { continue };
            let left = 2 + glyph.x.round() as i32 + i32::from(bitmap.left);
            let above = top as i32 + glyph.y.round() as i32 - i32::from(bitmap.top);
            for dy in 0..i32::from(bitmap.h) {
                let y = above + dy;
                if !(0..height as i32).contains(&y) { continue; }
                for dx in 0..i32::from(bitmap.w) {
                    let x = left + dx;
                    if !(0..width as i32).contains(&x) { continue; }
                    let address = bitmap.offset as usize + (dy * i32::from(bitmap.w) + dx) as usize;
                    let ink = done.data[address];
                    if ink > 0 {
                        let offset = y as usize * stride + x as usize * 4;
                        image[offset..offset+4].copy_from_slice(&[ink, ink, ink, 255]);
                    }
                }
            }
        }
    }
}
