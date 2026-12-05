//! The first model format, read for the one store (M1.R10, D02.1): a scene folder of stages
//! 002 to 005 becomes a model document (`lince_scene::doc`), from which a new store starts. The
//! one store never writes this format.
//!
//! Identities are kept: a `prefix_ULID` text id becomes the `Pid` its 26 digits spell, typed by
//! its kind (a part an `ObjectId`, a slot a `SlotId`, a document a `DocumentId`). Every
//! placement is posed in the root frame with no rotation (the first format has none). A
//! definition revision is keyed as [`super::model::key`] keys it, so the same folder always
//! gives the same document. Every coordinate keeps the exact decimal of the first format as its
//! provenance beside its binary value (D02.5).

use super::*;
use lince_scene::doc::Document;

/// The model document published in the folder `dir` of the first format.
pub fn read(dir: &Path) -> io::Result<Document> {
    convert(&legacy::open(dir)?.scene)
}

/// The model document of a scene.
pub fn convert(scene: &Scene) -> io::Result<Document> {
    model::to_document(scene)
}
