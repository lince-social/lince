use super::font::{FaceId, FontDb};
use crate::shell::placements::Row;
use swash::scale::{Render, ScaleContext, Source};
use swash::zeno::{Format, Vector};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GlyphReq {
    pub gid: u16,
    pub g_local: u32,
}

#[derive(Clone, Debug, Default)]
pub struct RasterRequest {
    pub set: u32,
    pub face: FaceId,
    pub ppem_64: u32,
    pub bins: u8,
    pub hinted: bool,
    pub glyphs: Vec<GlyphReq>,
    pub rows: Vec<Row>,
    pub curves: Vec<(u32, u16)>,
    pub titles: Vec<TitleReq>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TitleReq {
    pub text: std::sync::Arc<str>,
    pub face: FaceId,
    pub size: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TitleGlyph {
    pub face: FaceId,
    pub gid: u16,
    pub x: f32,
    pub y: f32,
    pub bbox: [i16; 4],
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ShapedTitle {
    pub text: std::sync::Arc<str>,
    pub size: f32,
    pub glyphs: Vec<TitleGlyph>,
    pub width: f32,
    pub upem: Vec<(FaceId, u16)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RasterImage {
    pub g_local: u32,
    pub bin: u8,
    pub w: u16,
    pub h: u16,
    pub left: i16,
    pub top: i16,
    pub offset: u32,
}

#[derive(Clone, Debug, Default)]
pub struct RasterDone {
    pub set: u32,
    pub images: Vec<RasterImage>,
    pub data: Vec<u8>,
    pub rows: Vec<Row>,
    pub curves: Vec<(u32, Vec<u32>)>,
    pub titles: Vec<ShapedTitle>,
    #[cfg(feature = "measure")]
    pub worker_ns: u64,
}

pub struct Rasterizer {
    ctx: ScaleContext,
    titles: Option<super::titles::TitleShaper>,
}

impl std::fmt::Debug for Rasterizer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Rasterizer").finish_non_exhaustive()
    }
}

impl Default for Rasterizer {
    fn default() -> Self {
        Self::new()
    }
}

impl Rasterizer {
    pub fn new() -> Self {
        Rasterizer {
            ctx: ScaleContext::new(),
            titles: None,
        }
    }

    pub fn raster(&mut self, db: &FontDb, req: &RasterRequest) -> RasterDone {
        #[cfg(feature = "measure")]
        let t0 = crate::time::now_ns();
        let bins = req.bins.max(1);
        let mut done = RasterDone {
            set: req.set,
            images: Vec::with_capacity(req.glyphs.len() * bins as usize),
            rows: req.rows.clone(),
            curves: Vec::with_capacity(req.curves.len()),
            ..Default::default()
        };
        if !req.titles.is_empty() {
            let shaper = self.titles.get_or_insert_with(|| {
                super::titles::TitleShaper::new(std::sync::Arc::new(db.clone()))
            });
            done.titles = req.titles.iter().map(|t| shaper.shape(t)).collect();
        }
        for &(slot, gid) in &req.curves {
            done.curves.push((
                slot,
                super::curves::build(db, req.face, gid).unwrap_or_default(),
            ));
        }
        if req.glyphs.is_empty() {
            #[cfg(feature = "measure")]
            {
                done.worker_ns = crate::time::now_ns() - t0;
            }
            return done;
        }
        let Some(face) = db.face(req.face) else {
            return done;
        };
        let Some(font) = swash::FontRef::from_index(&face.data, face.index as usize) else {
            return done;
        };
        let ppem = req.ppem_64 as f32 / 64.0;
        let mut scaler = self.ctx.builder(font).size(ppem).hint(req.hinted).build();
        let sources = [Source::Outline];
        for g in &req.glyphs {
            for bin in 0..bins {
                let mut render = Render::new(&sources);
                render
                    .format(Format::Alpha)
                    .offset(Vector::new(bin as f32 / bins as f32, 0.0));
                let offset = done.data.len() as u32;
                let mut img = RasterImage {
                    g_local: g.g_local,
                    bin,
                    w: 0,
                    h: 0,
                    left: 0,
                    top: 0,
                    offset,
                };
                if let Some(image) = render.render(&mut scaler, g.gid) {
                    let p = image.placement;
                    if p.width > 0
                        && p.height > 0
                        && p.width <= 512
                        && p.height <= 512
                        && image.data.len() >= (p.width * p.height) as usize
                    {
                        img.w = p.width as u16;
                        img.h = p.height as u16;
                        img.left = p.left as i16;
                        img.top = p.top as i16;
                        done.data
                            .extend_from_slice(&image.data[..(p.width * p.height) as usize]);
                    }
                }
                done.images.push(img);
            }
        }
        #[cfg(feature = "measure")]
        {
            done.worker_ns = crate::time::now_ns() - t0;
        }
        done
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gid_of(db: &FontDb, ch: char) -> u16 {
        let face = db.face(0).unwrap();
        swash::FontRef::from_index(&face.data, 0)
            .unwrap()
            .charmap()
            .map(ch)
    }

    #[test]
    fn titles_in_a_request_come_back_shaped() {
        let db = crate::text::font::ui_font_db().unwrap();
        let req = RasterRequest {
            titles: vec![TitleReq {
                text: "Notes".into(),
                face: 0,
                size: 14.0,
            }],
            ..Default::default()
        };
        let done = Rasterizer::new().raster(&db, &req);
        assert_eq!(done.titles.len(), 1);
        assert_eq!(
            (done.titles[0].glyphs.len(), &*done.titles[0].text),
            (5, "Notes")
        );
        assert!(
            done.images.is_empty() && done.curves.is_empty(),
            "nothing else was asked for"
        );
    }

    #[test]
    fn four_bins_per_glyph_with_plausible_sizes() {
        let db = crate::text::font::ui_font_db().unwrap();
        let mut r = Rasterizer::new();
        let req = RasterRequest {
            set: 0,
            face: 0,
            ppem_64: 11 * 64,
            bins: 4,
            hinted: true,
            glyphs: vec![
                GlyphReq {
                    gid: gid_of(&db, 'H'),
                    g_local: 0,
                },
                GlyphReq {
                    gid: gid_of(&db, ' '),
                    g_local: 1,
                },
            ],
            ..Default::default()
        };
        let done = r.raster(&db, &req);
        assert_eq!(done.images.len(), 8);
        for img in &done.images[..4] {
            assert!(
                (4..=12).contains(&img.w) && (6..=11).contains(&img.h),
                "H at 11 px: {img:?}"
            );
            assert!(
                img.top >= 6 && img.top <= 10,
                "top bearing of a capital: {img:?}"
            );
            let bytes = &done.data
                [img.offset as usize..img.offset as usize + img.w as usize * img.h as usize];
            assert!(bytes.iter().any(|&b| b > 200), "solid stems");
        }
        for img in &done.images[4..] {
            assert_eq!((img.w, img.h), (0, 0), "a space has no image");
        }
    }

    #[test]
    fn bins_shift_the_image_and_the_raster_is_deterministic() {
        let db = crate::text::font::ui_font_db().unwrap();
        let req = RasterRequest {
            set: 0,
            face: 0,
            ppem_64: 11 * 64,
            bins: 4,
            hinted: true,
            glyphs: vec![GlyphReq {
                gid: gid_of(&db, 'l'),
                g_local: 0,
            }],
            ..Default::default()
        };
        let a = Rasterizer::new().raster(&db, &req);
        let b = Rasterizer::new().raster(&db, &req);
        assert_eq!(a.images, b.images);
        assert_eq!(a.data, b.data);
        let slice = |i: usize| {
            let img = a.images[i];
            a.data[img.offset as usize..img.offset as usize + img.w as usize * img.h as usize]
                .to_vec()
        };
        assert!(
            slice(0) != slice(2)
                || a.images[0].left != a.images[2].left
                || a.images[0].w != a.images[2].w
        );
    }

    #[test]
    fn a_ladder_request_gives_one_unhinted_image_per_glyph_and_curves_on_request() {
        let db = FontDb::clone(&crate::text::font::ui_font_db().unwrap());
        let (h, o) = (gid_of(&db, 'H'), gid_of(&db, 'O'));
        let req = RasterRequest {
            set: 3,
            face: 0,
            ppem_64: (11.3137 * 64.0) as u32,
            bins: 1,
            hinted: false,
            glyphs: vec![GlyphReq { gid: h, g_local: 0 }],
            curves: vec![(40, o)],
            ..Default::default()
        };
        let done = Rasterizer::new().raster(&db, &req);
        assert_eq!(done.images.len(), 1, "one bin");
        assert!(done.images[0].w > 0);
        assert_eq!(done.curves.len(), 1);
        assert_eq!(done.curves[0].0, 40);
        assert!(!done.curves[0].1.is_empty());
    }

    #[test]
    fn hinting_keeps_stems_on_pixel_rows() {
        let db = crate::text::font::ui_font_db().unwrap();
        let req = RasterRequest {
            set: 0,
            face: 0,
            ppem_64: 12 * 64,
            bins: 4,
            hinted: true,
            glyphs: vec![GlyphReq {
                gid: gid_of(&db, 'T'),
                g_local: 0,
            }],
            ..Default::default()
        };
        let done = Rasterizer::new().raster(&db, &req);
        let img = done.images[0];
        let row0 = &done.data[img.offset as usize..img.offset as usize + img.w as usize];
        let max = row0.iter().copied().max().unwrap_or(0);
        assert!(
            max >= 160,
            "top bar of T lands on a pixel row: max coverage {max}"
        );
    }
}
