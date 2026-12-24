use super::*;
use lince_scene::doc::Document;

pub fn read(dir: &Path) -> io::Result<Document> {
    convert(&legacy::open(dir)?.scene)
}

pub fn convert(scene: &Scene) -> io::Result<Document> {
    model::to_document(scene)
}
