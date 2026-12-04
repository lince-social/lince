//! Compose placement text and board cards in measured surface space, then sample
//! that image through the inverse calibration at the projector's own resolution.
use super::*;
use resvg::{tiny_skia, usvg};
use std::{
    fmt::Write,
    sync::{
        OnceLock,
        atomic::{AtomicBool, Ordering},
    },
};

fn options() -> usvg::Options<'static> {
    static FONTS: OnceLock<Arc<usvg::fontdb::Database>> = OnceLock::new();
    let fonts = FONTS.get_or_init(|| {
        let mut db = usvg::fontdb::Database::new();
        db.load_font_data(lince_stage::text::font::UI_FACE_BYTES.to_vec());
        db.set_sans_serif_family("Lato");
        Arc::new(db)
    });
    usvg::Options {
        font_family: "Lato".into(),
        fontdb: fonts.clone(),
        ..Default::default()
    }
}

fn escape_text(svg: &mut String, c: char) {
    match c {
        '<' => svg.push_str("&lt;"),
        '>' => svg.push_str("&gt;"),
        '&' => svg.push_str("&amp;"),
        c if !c.is_control() && c != '\u{fffe}' && c != '\u{ffff}' => svg.push(c),
        _ => (),
    }
}

struct Layer {
    pixels: tiny_skia::Pixmap,
    svg: String,
}

impl Layer {
    fn flush(&mut self) -> Result<(), String> {
        if self.svg.is_empty() {
            return Ok(());
        }
        let (w, h) = (self.pixels.width(), self.pixels.height());
        let doc = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}">{}</svg>"#,
            self.svg
        );
        let tree = usvg::Tree::from_str(&doc, &options()).map_err(|e| e.to_string())?;
        resvg::render(
            &tree,
            tiny_skia::Transform::identity(),
            &mut self.pixels.as_mut(),
        );
        self.svg.clear();
        Ok(())
    }

    fn thumbnail(&mut self, tile: &mesh::Tile, a: [f64; 2], b: [f64; 2]) -> Result<(), String> {
        self.flush()?;
        let (w, h) = (self.pixels.width(), self.pixels.height());
        let [x, y, width, height] = tile.rect;
        let left = (a[0].max(x).clamp(0., 1.) * f64::from(w)).floor() as u32;
        let top = (a[1].max(y).clamp(0., 1.) * f64::from(h)).floor() as u32;
        let right = (b[0].min(x + width).clamp(0., 1.) * f64::from(w)).ceil() as u32;
        let bottom = (b[1].min(y + height).clamp(0., 1.) * f64::from(h)).ceil() as u32;
        let (pixels, _) = self.pixels.data_mut().as_chunks_mut::<4>();
        for py in top..bottom {
            let v = (f64::from(py) + 0.5) / f64::from(h);
            if v < a[1] || v >= b[1] {
                continue;
            }
            for px in left..right {
                let u = (f64::from(px) + 0.5) / f64::from(w);
                if u < a[0] || u >= b[0] {
                    continue;
                }
                tile.paint(u, v, &mut pixels[py as usize * w as usize + px as usize]);
            }
        }
        Ok(())
    }
}

fn tile(
    layer: &mut Layer,
    quad: &model::Quad,
    points: &[[f64; 2]; 4],
    dims: [u32; 2],
    caption: &str,
    fill: &str,
    font: f64,
    image: Option<&mesh::Tile>,
) -> Result<(), String> {
    let (Ok(a), Ok(b)) = (quad.map(points[0], true), quad.map(points[2], true)) else {
        return Ok(());
    };
    let svg = &mut layer.svg;
    let x = a[0] * f64::from(dims[0]);
    let y = a[1] * f64::from(dims[1]);
    let width = (b[0] - a[0]) * f64::from(dims[0]);
    let height = (b[1] - a[1]) * f64::from(dims[1]);
    if width < 1. || height < 1. {
        return Ok(());
    }
    let _ = write!(
        svg,
        r#"<svg x="{x}" y="{y}" width="{width}" height="{height}" overflow="hidden"><rect width="100%" height="100%" fill="{fill}"/>"#
    );
    let font = font.min(height * 0.8).max(5.);
    let text_x = image.map_or(3., |t| {
        ((t.rect[0] + t.rect[2] - a[0]) * f64::from(dims[0])).max(0.) + 3.
    });
    let columns = ((width - text_x - 3.) / (font * 0.54)).floor().max(1.) as usize;
    let mut baseline = font;
    for line in caption.lines() {
        let mut chars = line.chars().peekable();
        loop {
            if baseline > height {
                break;
            }
            let _ = write!(
                svg,
                r##"<text x="{text_x}" y="{baseline}" font-family="Lato" font-size="{font}" fill="#ffffff">"##
            );
            for ch in chars.by_ref().take(columns) {
                escape_text(svg, ch)
            }
            svg.push_str("</text>");
            baseline += font * 1.2;
            if chars.peek().is_none() {
                break;
            }
        }
        if baseline > height {
            break;
        }
    }
    svg.push_str("</svg>");
    if let Some(image) = image {
        layer.thumbnail(image, a, b)?;
    }
    Ok(())
}

fn local(
    surface: &projection::Surface,
    quad: &model::Quad,
    dims: [u32; 2],
) -> Result<tiny_skia::Pixmap, String> {
    let [w, h] = dims;
    let pixels = tiny_skia::Pixmap::new(w, h).ok_or("Invalid calibrated surface size.")?;
    let mut layer = Layer {
        pixels,
        svg: format!(r##"<rect width="{w}" height="{h}" fill="#000000"/>"##),
    };
    let mut parts = surface.parts.iter().peekable();
    for (i, bounds) in surface.bounds.iter().enumerate() {
        tile(
            &mut layer,
            quad,
            bounds,
            dims,
            surface.labels.get(i).map_or("", String::as_str),
            "#293b48",
            19.,
            surface.images.get(&i),
        )?;
        while parts.peek().is_some_and(|p| p.owner == i) {
            let Some(part) = parts.next() else { break };
            let fill = if part.card { "#376378" } else { "#172a36" };
            tile(
                &mut layer,
                quad,
                &part.points,
                dims,
                &part.caption,
                fill,
                12.,
                part.image.as_ref(),
            )?;
        }
    }
    for pointer in &surface.pointers {
        let Ok([u, v]) = quad.map(*pointer, true) else {
            continue;
        };
        let (x, y) = (u * f64::from(w), v * f64::from(h));
        let _ = write!(
            layer.svg,
            r##"<circle cx="{x}" cy="{y}" r="7" fill="#191d20" stroke="#fff399" stroke-width="3"/>"##
        );
    }
    layer.flush()?;
    Ok(layer.pixels)
}

fn calibration_labels([width, height]: [u32; 2]) -> Result<tiny_skia::Pixmap, String> {
    let mut svg =
        format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height}">"#);
    let font = (f64::from(width.min(height)) * 0.043).clamp(8., 24.);
    for (u, v, anchor, label) in [
        (0.02, 0.19, "start", "TOP LEFT"),
        (0.98, 0.19, "end", "TOP RIGHT"),
        (0.98, 0.83, "end", "BOTTOM RIGHT"),
        (0.02, 0.83, "start", "BOTTOM LEFT"),
        (0.5, 0.61, "middle", "CENTER"),
    ] {
        let x = u * f64::from(width);
        let y = v * f64::from(height);
        let _ = write!(
            svg,
            r##"<text x="{x}" y="{y}" text-anchor="{anchor}" font-family="Lato" font-size="{font}" fill="#ffffff">{label}</text>"##
        );
    }
    svg.push_str("</svg>");
    rasterize(&svg, [width, height])
}

fn rasterize(svg: &str, [w, h]: [u32; 2]) -> Result<tiny_skia::Pixmap, String> {
    let tree = usvg::Tree::from_str(svg, &options()).map_err(|e| e.to_string())?;
    let mut pixels = tiny_skia::Pixmap::new(w, h).ok_or("Invalid calibrated surface size.")?;
    resvg::render(
        &tree,
        tiny_skia::Transform::identity(),
        &mut pixels.as_mut(),
    );
    Ok(pixels)
}

pub(super) fn render(
    picture: &Picture,
    size: [u32; 2],
    meters: [f64; 2],
    quad: model::Quad,
    cancel: &AtomicBool,
) -> Result<Arc<[u8]>, String> {
    let longest = meters[0].max(meters[1]);
    let dims = meters.map(|m| (m / longest * 1024.).round().clamp(64., 1024.) as u32);
    let local = match picture {
        Picture::Content(surface) => local(surface, &quad, dims)?,
        Picture::Pattern => calibration_labels(dims)?,
    };
    let matrix = quad.matrix()?.inverse().to_cols_array_2d();
    let [width, height] = size;
    let mut output = vec![0u8; width as usize * height as usize * 4];
    for (y, line) in output.chunks_exact_mut(width as usize * 4).enumerate() {
        if cancel.load(Ordering::Acquire) {
            return Err("Projector frame released.".into());
        }
        let v = (y as f64 + 0.5) / f64::from(height);
        let start = std::array::from_fn::<_, 3, _>(|i| matrix[1][i] * v + matrix[2][i]);
        for (x, rgba) in line.chunks_exact_mut(4).enumerate() {
            rgba[3] = 255;
            let u = (x as f64 + 0.5) / f64::from(width);
            let weight = matrix[0][2] * u + start[2];
            if weight <= 0. {
                continue;
            }
            let a = (matrix[0][0] * u + start[0]) / weight;
            let b = (matrix[0][1] * u + start[1]) / weight;
            if !(0.0..=1.0).contains(&a) || !(0.0..=1.0).contains(&b) {
                continue;
            }
            let x = (a * f64::from(dims[0] - 1)).round() as usize;
            let y = (b * f64::from(dims[1] - 1)).round() as usize;
            let offset = (y * dims[0] as usize + x) * 4;
            let pixel = &local.data()[offset..offset + 4];
            if pixel[3] == 255 {
                rgba[..3].copy_from_slice(&pixel[..3]);
            } else {
                let background = calibration::colour(a, b);
                for i in 0..3 {
                    rgba[i] = pixel[i]
                        + ((255 - u16::from(pixel[3])) * u16::from(background[i]) / 255) as u8;
                }
            }
        }
    }
    Ok(output.into())
}
