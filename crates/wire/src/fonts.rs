//! Font data shared by every thread that needs outlines (design: `02c` §7.1 `FontDb`).
//!
//! Immutable after start-up and shared by `Arc`: Content shapes with it, the Stage's raster
//! workers scale outlines from it, the Stage builds curve data from it. A face is known
//! everywhere by its index, a [`FaceId`]: the Program builds one database and hands the same
//! `Arc` to Content and to the Stage, so a face has the same index on both sides.

use crate::txn::FaceId;
use std::sync::Arc;

/// One font face.
#[derive(Clone, Debug)]
pub struct Face {
    /// The font file, shared by reference count.
    pub data: Arc<Vec<u8>>,
    /// Index of the face in the file (0 for a single font).
    pub index: u32,
    pub units_per_em: u16,
}

/// The faces known to the process, by [`FaceId`].
#[derive(Clone, Debug, Default)]
pub struct FontDb {
    pub faces: Vec<Face>,
}

impl FontDb {
    /// Adds a face; returns its id.
    pub fn push(&mut self, face: Face) -> FaceId {
        self.faces.push(face);
        (self.faces.len() - 1) as FaceId
    }

    pub fn face(&self, id: FaceId) -> Option<&Face> {
        self.faces.get(id as usize)
    }
}
