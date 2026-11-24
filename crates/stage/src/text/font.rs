//! Font data shared by every thread that needs outlines (design: `02c` §7.1 `FontDb`).
//!
//! Immutable after start-up: Content shapes with it, raster workers scale outlines from it. The
//! Stage never touches font bytes; it only knows faces by index.

use std::sync::Arc;

/// Index of a face in the [`FontDb`] (crosses in font and glyph definitions).
pub use lince_wire::FaceId;

/// The UI face. DECISIONS.md D-13: Lato Regular from the project's font assets.
pub const UI_FACE_BYTES: &[u8] = include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../institute/assets/fonts/Lato/Lato-Regular.ttf"));

/// One font face.
#[derive(Clone, Debug)]
pub struct Face {
    /// The font file. Shared with the shaper by reference count.
    pub data: Arc<Vec<u8>>,
    /// Index of the face in the file (0 for a single font).
    pub index: u32,
    pub units_per_em: u16,
}

/// The faces known to the process.
#[derive(Clone, Debug, Default)]
pub struct FontDb {
    pub faces: Vec<Face>,
}

impl FontDb {
    /// The database with the UI face only: what the Summary labels need.
    pub fn with_ui_face() -> Result<Arc<FontDb>, String> {
        let mut db = FontDb::default();
        db.add_face(Arc::new(UI_FACE_BYTES.to_vec()), 0)?;
        Ok(Arc::new(db))
    }

    /// Adds a face; returns its id.
    pub fn add_face(&mut self, data: Arc<Vec<u8>>, index: u32) -> Result<FaceId, String> {
        let font = swash::FontRef::from_index(&data, index as usize).ok_or_else(|| "not a font file".to_string())?;
        let units_per_em = font.metrics(&[]).units_per_em;
        if units_per_em == 0 {
            return Err("font without units per em".into());
        }
        self.faces.push(Face { data, index, units_per_em });
        Ok((self.faces.len() - 1) as FaceId)
    }

    pub fn face(&self, id: FaceId) -> Option<&Face> {
        self.faces.get(id as usize)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ui_face_loads() {
        let db = FontDb::with_ui_face().unwrap();
        assert_eq!(db.faces.len(), 1);
        assert!(db.faces[0].units_per_em >= 1000);
    }
}
