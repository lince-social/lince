use resvg::{tiny_skia, usvg};
use std::{
    fmt::Write,
    sync::{Arc, OnceLock},
};

pub(super) const SIZE: [u32; 2] = [650, 320];
pub(super) const BG: &str = "#101f30";
pub(super) const PANEL: &str = "#1e3549";
pub(super) const MINT: &str = "#50e6c5";
pub(super) const GOLD: &str = "#ffbd57";
pub(super) const RED: &str = "#ff796c";
pub(super) const SKY: &str = "#7fc7ff";
pub(super) const DIM: &str = "#9cb7cd";
pub(super) const WHITE: &str = "#e4f4ff";

pub(super) struct Art(
    String,
    Option<(lince_components::lynx::Frame, usize, usize, usize)>,
);

impl Art {
    pub fn new() -> Self {
        let mut out = Self(
            format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 650 320" width="650" height="320"><rect width="650" height="320" fill="{BG}"/>"#
            ),
            None,
        );
        for x in 0..17 {
            out.line(x as f64 * 40., 0., x as f64 * 40., 320., "#192b3c", 0.8);
        }
        for y in 0..9 {
            out.line(0., y as f64 * 40., 650., y as f64 * 40., "#192b3c", 0.8);
        }
        out
    }
    pub fn raw(&mut self, svg: &str) {
        self.0.push_str(svg)
    }
    pub fn line(&mut self, x: f64, y: f64, x2: f64, y2: f64, color: &str, width: f64) {
        write!(self.0,r#"<path d="M{x} {y} L{x2} {y2}" stroke="{color}" fill="none" stroke-width="{width}" stroke-linecap="round"/>"#).unwrap();
    }
    pub fn rect(&mut self, x: f64, y: f64, w: f64, h: f64, c: &str) {
        if w <= 0. || h <= 0. {
            return;
        }
        write!(
            self.0,
            r#"<rect x="{x}" y="{y}" width="{w}" height="{h}" rx="3" fill="{c}"/>"#
        )
        .unwrap();
    }
    pub fn circle(&mut self, x: f64, y: f64, r: f64, c: &str) {
        write!(self.0, r#"<circle cx="{x}" cy="{y}" r="{r}" fill="{c}"/>"#).unwrap();
    }
    pub fn path(&mut self, d: &str, fill: &str, stroke: &str, width: f64) {
        write!(self.0,r#"<path d="{d}" fill="{fill}" stroke="{stroke}" stroke-width="{width}" stroke-linejoin="round" stroke-linecap="round"/>"#).unwrap();
    }
    pub fn text(&mut self, x: f64, y: f64, txt: &str, color: &str, size: u16) {
        let t = txt
            .chars()
            .filter(|c| !c.is_control())
            .take(86)
            .collect::<String>()
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;");
        write!(
            self.0,
            r#"<text x="{x}" y="{y}" font-size="{size}" fill="{color}">{t}</text>"#
        )
        .unwrap();
    }
    pub fn label(&mut self, x: f64, y: f64, t: &str) {
        self.text(x, y, t, WHITE, 14);
    }
    pub fn bar(&mut self, x: f64, y: f64, w: f64, h: f64, t: f64, c: &str) {
        self.rect(x, y, w, h, PANEL);
        self.rect(x, y, w * t.clamp(0., 1.), h, c);
    }
    pub fn lynx(&mut self, frame: lince_components::lynx::Frame, x: usize, y: usize, edge: usize) {
        self.1 = Some((frame, x, y, edge.min(320)));
    }
    pub fn finish(mut self) -> Arc<[u8]> {
        self.raw("</svg>");
        static DB: OnceLock<Arc<usvg::fontdb::Database>> = OnceLock::new();
        let fontdb = DB.get_or_init(|| {
            let mut db = usvg::fontdb::Database::new();
            db.load_font_data(lince_stage::text::font::UI_FACE_BYTES.to_vec());
            db.set_sans_serif_family("Lato");
            Arc::new(db)
        });
        let options = usvg::Options {
            fontdb: fontdb.clone(),
            font_family: "Lato".into(),
            ..Default::default()
        };
        let tree = usvg::Tree::from_str(&self.0, &options).expect("valid practice diagram");
        let mut pix = tiny_skia::Pixmap::new(SIZE[0], SIZE[1]).unwrap();
        resvg::render(&tree, tiny_skia::Transform::identity(), &mut pix.as_mut());
        if let Some((frame, x, y, n)) = self.1 {
            let mut rgba = vec![0; n * n * 4];
            lince_components::lynx::Painter::default().draw(frame, n, &mut rgba);
            for (i, src) in rgba.chunks_exact(4).enumerate() {
                let (px, py) = (x + i % n, y + i / n);
                if src[3] == 0 || px >= SIZE[0] as usize || py >= SIZE[1] as usize {
                    continue;
                }
                let off = 4 * (py * SIZE[0] as usize + px);
                let blend = src[3] as u16;
                for (dst, channel) in pix.data_mut()[off..off + 3].iter_mut().zip(src) {
                    *dst = ((*channel as u16 * blend + *dst as u16 * (255 - blend)) / 255) as u8;
                }
            }
        }
        pix.take().into()
    }
}
