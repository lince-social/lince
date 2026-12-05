//! M8 sealed-input worker method for offline material evidence and signed-off decisions.
use lince_specimen::properties::pack;
pub const METHOD: &str = "materials.offline-pack/1";
pub fn run(input: &[u8], parameters: &[u8]) -> Result<Vec<u8>, String> {
    if !parameters.is_empty() {
        return Err("material importer takes no parameters".into());
    }
    let (pack, selection) = pack::open(input)?;
    pack::save(&pack, selection.as_ref())
}
