//! The CJK face (Han, Kana, Hangul), read the first time a text needs it.
//!
//! Noto Sans Mono CJK JP is 16 MB, so it is neither in the font database built at start
//! (`window::font_db`) nor in the program's own bytes: it is a file, read on one of Content's
//! job workers when the first label, field, code line or terminal cell holds a character it is
//! for (`lince_content::late_face`), and set in the database's late slot
//! (`lince_wire::fonts`), whose id — the one after the start's faces — Content and the raster
//! worker both know from the start. A run that never shows such text never opens the file.
//!
//! Where the file is looked for, in order ([`candidates`]):
//! 1. `LINCE_CJK_FONT`, a path to a font file (any face that covers these scripts);
//! 2. the installation: `share/lince/fonts/NotoSansMonoCJK/` beside the program's `bin/`;
//! 3. the repository the program was built from (`institute/assets/fonts/NotoSansMonoCJK/`).
//!
//! When none is a readable font, one line says so on standard error and such text keeps the
//! missing-glyph boxes, as before this file existed.

use lince_stage::text::font::{Face, face_from_bytes};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// A path to the font file to use instead of the bundled one.
pub(crate) const ENV: &str = "LINCE_CJK_FONT";

/// The bundled face's file, in its directory of the font assets.
const FILE: &str = "NotoSansMonoCJK/NotoSansMonoCJKjp-Regular.otf";

/// The largest file read as the face: four times the bundled one. A path that names something
/// else (a device, a huge file) is refused before a byte is read.
const MAX_BYTES: u64 = 64 << 20;

/// Where the face's file is looked for, in order: the variable's value, the installation's
/// `share` directory beside `exe`'s `bin`, the repository.
fn candidates(env: Option<PathBuf>, exe: Option<&Path>) -> Vec<PathBuf> {
    let mut out = Vec::with_capacity(3);
    if let Some(path) = env.filter(|p| !p.as_os_str().is_empty()) {
        out.push(path);
    }
    if let Some(prefix) = exe.and_then(Path::parent).and_then(Path::parent) {
        out.push(prefix.join("share/lince/fonts").join(FILE));
    }
    out.push(
        Path::new(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../institute/assets/fonts"
        ))
        .join(FILE),
    );
    out
}

/// The face read from `path`: a regular file of at most [`MAX_BYTES`] that parses as a font.
fn read(path: &Path) -> Result<Face, String> {
    let meta = std::fs::metadata(path).map_err(|e| e.to_string())?;
    if !meta.is_file() {
        return Err("not a file".into());
    }
    if meta.len() > MAX_BYTES {
        return Err(format!(
            "{} bytes: more than a font file's {MAX_BYTES}",
            meta.len()
        ));
    }
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    face_from_bytes(Arc::new(bytes), 0)
}

/// The first of `paths` that is a readable font; the reasons the others were not, otherwise.
fn load_from(paths: &[PathBuf]) -> Result<Face, String> {
    let mut why = String::new();
    for path in paths {
        match read(path) {
            Ok(face) => return Ok(face),
            Err(e) => {
                if !why.is_empty() {
                    why.push_str("; ");
                }
                why.push_str(&format!("{}: {e}", path.display()));
            }
        }
    }
    Err(why)
}

/// Reads the face: Content's loader, run once on a worker.
fn load() -> Option<Face> {
    let exe = std::env::current_exe().ok();
    match load_from(&candidates(
        std::env::var_os(ENV).map(PathBuf::from),
        exe.as_deref(),
    )) {
        Ok(face) => Some(face),
        Err(why) => {
            eprintln!(
                "lince-interface: the CJK face was not loaded, Han, Kana and Hangul text shows boxes ({why})"
            );
            None
        }
    }
}

/// Names the loader to Content: nothing is read until a text needs the face.
pub(crate) fn install(w: &mut lince_content::world::World) {
    w.set_late_face_loader(Box::new(load));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_variable_comes_first_then_the_installation_then_the_repository() {
        let all = candidates(
            Some(PathBuf::from("/tmp/a.otf")),
            Some(Path::new("/opt/lince/bin/lince-interface")),
        );
        assert_eq!(all.len(), 3);
        assert_eq!(all[0], PathBuf::from("/tmp/a.otf"));
        assert_eq!(
            all[1],
            PathBuf::from(
                "/opt/lince/share/lince/fonts/NotoSansMonoCJK/NotoSansMonoCJKjp-Regular.otf"
            )
        );
        assert!(
            all[2]
                .ends_with("institute/assets/fonts/NotoSansMonoCJK/NotoSansMonoCJKjp-Regular.otf")
        );
        assert_eq!(
            candidates(Some(PathBuf::new()), Some(Path::new("lince-interface"))).len(),
            1
        );
    }

    #[test]
    fn what_is_not_a_font_file_is_refused_with_its_reason() {
        let dir = std::env::temp_dir();
        assert!(read(&dir).is_err(), "a directory");
        let missing = dir.join("lince-interface-no-such-font.otf");
        let e = load_from(&[missing.clone(), dir.clone()]).expect_err("neither is a font");
        assert!(
            e.contains(&missing.display().to_string()) && e.contains("; "),
            "{e}"
        );
    }

    #[test]
    fn the_repositorys_face_is_a_font() {
        let face = load_from(&candidates(None, None)).expect("the bundled face");
        assert!(face.units_per_em >= 1000 && face.data.len() > 1 << 20);
    }
}
