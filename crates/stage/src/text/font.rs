//! Font data shared by every thread that needs outlines (design: `02c` §7.1 `FontDb`).
//!
//! The database itself is part of the contract (`lince_wire::FontDb`): Content shapes with it,
//! raster workers scale outlines from it. The Stage never touches font bytes on its own thread;
//! it knows faces by index. This module loads faces.

use std::sync::Arc;

/// Index of a face in the [`FontDb`] (crosses in font and glyph definitions).
pub use lince_wire::FaceId;
pub use lince_wire::fonts::{Face, FontDb};

/// The UI face. DECISIONS.md D-13: Lato Regular from the project's font assets.
pub const UI_FACE_BYTES: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../institute/assets/fonts/Lato/Lato-Regular.ttf"
));

/// Reads a face from a font file: checks that it parses and takes its units per em.
pub fn face_from_bytes(data: Arc<Vec<u8>>, index: u32) -> Result<Face, String> {
    let font = swash::FontRef::from_index(&data, index as usize)
        .ok_or_else(|| "not a font file".to_string())?;
    let units_per_em = font.metrics(&[]).units_per_em;
    if units_per_em == 0 {
        return Err("font without units per em".into());
    }
    Ok(Face {
        data,
        index,
        units_per_em,
    })
}

/// The database with the UI face only (face 0): what the Summary labels need.
pub fn ui_font_db() -> Result<Arc<FontDb>, String> {
    let mut db = FontDb::default();
    db.push(face_from_bytes(Arc::new(UI_FACE_BYTES.to_vec()), 0)?);
    Ok(Arc::new(db))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ui_face_loads() {
        let db = ui_font_db().unwrap();
        assert_eq!(db.faces.len(), 1);
        assert!(db.faces[0].units_per_em >= 1000);
    }

    #[test]
    fn garbage_is_not_a_face() {
        assert!(face_from_bytes(Arc::new(vec![1, 2, 3]), 0).is_err());
    }
}
