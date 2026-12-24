use std::sync::Arc;

pub use lince_wire::FaceId;
pub use lince_wire::fonts::{Face, FontDb};

pub const UI_FACE_BYTES: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../institute/assets/fonts/Lato/Lato-Regular.ttf"
));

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
