//! Mermaid diagrams (DE53–DE56): a diagram's source rendered to a picture, off the Content
//! thread. Pure functions: the caller runs [`render`] in a job (`World::job`) and shows the
//! picture it gives. Nothing here draws: the renderer makes an SVG, which is rasterised on the
//! CPU and handed to Content as a PNG, like any other picture.
//!
//! Its longest side is at most 1,600 px and at most 1.5 × its natural size; labels are in Lato;
//! pictures a diagram references are not loaded; the colours are the renderer's (DE55).

use std::sync::{Arc, OnceLock};

/// The largest source rendered (DE56).
pub const MAX_BYTES: usize = 16_384;
pub const MAX_LINES: usize = 256;
pub const TOO_LARGE: &str = "Diagram is too large to render (256 lines / 16 KB).";
/// What a renderer crash is reported as (DE56).
pub const CRASHED: &str = "Diagram syntax could not be rendered.";
pub const RENDERING: &str = "Rendering diagram…";

/// A rendered diagram: its PNG, or why not.
pub type Rendered = Result<Arc<[u8]>, Arc<str>>;

/// What a failure reads as (DE56): the reason, a blank line, then the diagram's source.
pub fn failure(source: &str, reason: &str) -> String {
    format!("Diagram could not be rendered: {reason}\n\n{source}")
}

fn fonts() -> &'static Arc<resvg::usvg::fontdb::Database> {
    static FONTS: OnceLock<Arc<resvg::usvg::fontdb::Database>> = OnceLock::new();
    FONTS.get_or_init(|| {
        let mut database = resvg::usvg::fontdb::Database::new();
        database.load_font_data(
            include_bytes!("../../../institute/assets/fonts/Lato/Lato-Regular.ttf").to_vec(),
        );
        database.set_sans_serif_family("Lato");
        database.set_serif_family("Lato");
        database.set_monospace_family("Lato");
        Arc::new(database)
    })
}

/// The diagram as straight-alpha RGBA pixels with their size.
fn rasterize(source: &str) -> Result<(u32, u32, Vec<u8>), String> {
    if source.len() > MAX_BYTES || source.lines().count() > MAX_LINES {
        return Err(TOO_LARGE.into());
    }
    let mut rendering = mermaid_rs_renderer::RenderOptions::default();
    rendering.theme.font_family = "Lato".into();
    let svg = mermaid_rs_renderer::render_with_options(source, rendering)
        .map_err(|error| error.to_string())?;
    let mut options = resvg::usvg::Options {
        font_family: "Lato".into(),
        fontdb: fonts().clone(),
        ..Default::default()
    };
    options.image_href_resolver.resolve_string = Box::new(|_, _| None);
    options.image_href_resolver.resolve_data = Box::new(|_, _, _| None);
    let tree = resvg::usvg::Tree::from_str(&svg, &options).map_err(|error| error.to_string())?;
    let size = tree.size();
    let scale = (1600.0 / size.width().max(size.height())).min(1.5);
    let width = (size.width() * scale).ceil().max(1.0) as u32;
    let height = (size.height() * scale).ceil().max(1.0) as u32;
    let mut pixmap =
        resvg::tiny_skia::Pixmap::new(width, height).ok_or("Diagram size is invalid")?;
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    let mut pixels = pixmap.take();
    for rgba in pixels.chunks_exact_mut(4) {
        let alpha = u32::from(rgba[3]);
        if alpha > 0 {
            for c in &mut rgba[..3] {
                *c = ((u32::from(*c) * 255) / alpha).min(255) as u8;
            }
        }
    }
    Ok((width, height, pixels))
}

/// Renders `source` to a PNG. A crash of the renderer is a failure of this diagram, not of the
/// program.
pub fn render(source: &str) -> Rendered {
    let pixels =
        std::panic::catch_unwind(|| rasterize(source)).unwrap_or_else(|_| Err(CRASHED.into()));
    let (width, height, pixels) = pixels.map_err(|why| Arc::<str>::from(why))?;
    let picture = image::RgbaImage::from_raw(width, height, pixels)
        .ok_or_else(|| Arc::<str>::from("Diagram size is invalid"))?;
    let mut png = std::io::Cursor::new(Vec::new());
    picture
        .write_to(&mut png, image::ImageFormat::Png)
        .map_err(|error| Arc::<str>::from(error.to_string()))?;
    Ok(Arc::from(png.into_inner()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_diagram_over_the_limits_is_refused_before_rendering() {
        let long = "graph TD\n".to_string() + &"a --> b\n".repeat(MAX_LINES);
        assert_eq!(render(&long), Err(Arc::from(TOO_LARGE)));
        assert_eq!(
            render(&"x".repeat(MAX_BYTES + 1)),
            Err(Arc::from(TOO_LARGE))
        );
        assert!(
            failure("graph TD", "why")
                .starts_with("Diagram could not be rendered: why\n\ngraph TD")
        );
    }

    #[test]
    fn a_small_diagram_renders_to_a_png() {
        let png = render("graph TD\n  A[Start] --> B[End]\n").expect("a picture");
        assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
    }
}
