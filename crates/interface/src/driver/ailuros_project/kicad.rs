//! **Open KiCad project** (01): an existing KiCad project captured whole into `electronics/`.
//!
//! The builder types the `.kicad_pro` name and grants its folder for reading; the folder's path
//! reaches [`Session::capture_kicad`] through the folder-grant resolver
//! ([`super::unpack::folder_of`]) and never through a component. `KiCad capture` then shows what
//! was captured (path, kind and SHA-256), what was considered and left out with its reason, and
//! what this build only reads. A refusal is shown as the session words it, and stages nothing.

use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;

use lince_ailuros_project::session::{Capture, CapturedKind, Session};
use lince_content::reactive::RtExt;
use lince_content::rows::NodeIdx;
use lince_content::style::{LayoutStyle, Sizing};
use lince_content::world::World;
use lince_controls::look;

use super::{Ask, Castle, caption, pick, project};

/// The field, the command and the capture's status, in the Project group.
pub(crate) fn controls(w: &mut World, section: NodeIdx, view: &Rc<Castle>) {
    let row = look::wrap_row(w, section);
    let column = look::column(w, row, 2.);
    caption(w, column, "KiCad project file");
    let file = look::input(
        w,
        column,
        LayoutStyle::default().w(Sizing::Fixed(200.)),
        "KiCad project file",
        "",
        128,
    );
    {
        let v = view.clone();
        look::button(w, row, "Open KiCad project", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project before capturing a KiCad project.");
            };
            let name = look::field_text(w, file);
            if name.is_empty() {
                return v.say(w, "Type the .kicad_pro file's name, then choose its folder.");
            }
            v.say(
                w,
                format!("Choose the folder that holds {name}: it is read, never written."),
            );
            *shared.capturing.borrow_mut() = Some(name);
            pick(w, v.item, Ask::KicadFolder);
        });
    }
    let v = view.clone();
    look::status(w, section, "KiCad capture", move |w| {
        let Some(shared) = v.shared(w) else {
            return Arc::from("no project opened");
        };
        let _ = w.get(shared.turn);
        Arc::from(
            shared
                .captured
                .borrow()
                .clone()
                .unwrap_or_else(|| "no KiCad project captured".to_owned()),
        )
    });
}

/// A read folder grant arrived for `Open KiCad project`.
pub(crate) fn granted(w: &mut World, view: &Rc<Castle>, source: &str, name: &str) {
    let Some(shared) = view.shared(w) else {
        return view.say(w, "Open or start a project before capturing a KiCad project.");
    };
    let Some(file) = shared.capturing.borrow_mut().take() else {
        return view.say(w, "No KiCad project file was named. Type it and press Open KiCad project.");
    };
    let root = match super::unpack::folder_of(w, source, false) {
        Ok(root) => root,
        Err(why) => return view.say(w, why),
    };
    let captured = capture(&mut shared.session.borrow_mut(), &root, &file);
    match captured {
        Ok(text) => {
            *shared.work.contents.borrow_mut() =
                project::staged_contents(&shared.session.borrow());
            *shared.captured.borrow_mut() = Some(text);
            shared.changed(w);
            view.say(w, format!("Captured {file} from the folder {name} into electronics/."));
        }
        // The session's own words, verbatim: nothing was staged.
        Err(why) => {
            shared.changed(w);
            view.say(w, why);
        }
    }
}

/// Captures `file` from `root` and says what happened, or the refusal verbatim.
pub(crate) fn capture(session: &mut Session, root: &Path, file: &str) -> Result<String, String> {
    session
        .capture_kicad(root, file)
        .map(|capture| described(&capture))
        .map_err(|e| e.to_string())
}

fn kind(kind: CapturedKind) -> &'static str {
    match kind {
        CapturedKind::Project => "project",
        CapturedKind::Sheet => "sheet",
        CapturedKind::Board => "board",
        CapturedKind::CustomRules => "custom rules",
        CapturedKind::LibraryTable => "library table",
        CapturedKind::SymbolLibrary => "symbol library",
        CapturedKind::Footprint => "footprint",
        CapturedKind::Model => "model",
    }
}

/// Three lines: captured, left out and read only, each item with what it is or why.
pub(crate) fn described(capture: &Capture) -> String {
    let list = |items: Vec<String>| {
        if items.is_empty() {
            "none".to_owned()
        } else {
            items.join(" · ")
        }
    };
    let captured = capture
        .captured
        .iter()
        .map(|c| format!("{} ({}, sha256 {})", c.path, kind(c.kind), c.sha256))
        .collect();
    let left_out = capture
        .left_out
        .iter()
        .map(|l| format!("{}: {}", l.from, l.reason))
        .collect();
    let read_only = capture
        .read_only
        .iter()
        .map(|(path, why)| format!("{path}: {why}"))
        .collect();
    format!(
        "captured {}: {}\nleft out: {}\nread only: {}",
        capture.captured.len(),
        list(captured),
        list(left_out),
        list(read_only)
    )
}

/// Places a KiCad project in `dir` for a case (`kicad "<folder>"`): the example divider's KiCad
/// files, with a per-user `.kicad_prl` and an autosave beside them that a capture leaves out.
pub(crate) fn place_sample(dir: &Path) -> Result<Vec<(String, String)>, String> {
    let example = super::validated(super::EXAMPLE.to_vec(), super::EXAMPLE_NAME)?;
    let mut read = Vec::new();
    let mut write = |name: &str, bytes: &[u8]| -> Result<(), String> {
        let path = dir.join(name);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        std::fs::write(&path, bytes).map_err(|e| format!("{}: {e}", path.display()))?;
        read.push((format!("KiCad/{name}"), crate::driver::verification::sha256(bytes)));
        Ok(())
    };
    let mut placed = 0;
    for (path, staged) in example.session.sources() {
        if let Some(rest) = path.strip_prefix(lince_ailuros_project::session::KICAD_DIRECTORY) {
            write(rest, &staged.bytes)?;
            placed += 1;
        }
    }
    if placed == 0 {
        return Err("the example holds no KiCad files to place".to_owned());
    }
    write("divider.kicad_prl", b"{\n  \"board\": {},\n  \"meta\": {}\n}\n")?;
    let sheet = example
        .session
        .bytes_of("electronics/divider.kicad_sch")
        .ok_or("the example holds no divider sheet")?;
    write("_autosave-divider.kicad_sch", sheet)?;
    Ok(read)
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_ailuros_project::session::Seed;

    /// 01 line 43: the folder's per-user state and autosave are considered and left out with
    /// their reasons; the project's own files are captured with kind and digest; a name that is
    /// not a `.kicad_pro` is refused in the session's own words and stages nothing.
    #[test]
    fn a_kicad_folder_is_captured_whole_and_its_local_state_is_left_out_by_name() {
        let dir = std::env::temp_dir().join(format!("lince-kicad-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        place_sample(&dir).expect("placed");
        let (mut session, _) = Session::new_project("Captured", Seed::Experiment).expect("blank");

        let before: Vec<String> = session.sources().keys().cloned().collect();
        let refused = capture(&mut session, &dir, "divider.kicad_sch").expect_err("not a project");
        assert!(refused.contains("is not a KiCad project file name"), "{refused}");
        let after: Vec<String> = session.sources().keys().cloned().collect();
        assert_eq!(after, before, "a refusal stages nothing");

        let said = capture(&mut session, &dir, "divider.kicad_pro").expect("captured");
        let lines: Vec<&str> = said.lines().collect();
        assert_eq!(lines.len(), 3, "{said}");
        assert!(lines[0].contains("electronics/divider.kicad_pro (project, sha256 "), "{said}");
        assert!(lines[0].contains("electronics/divider.kicad_sch (sheet, sha256 "), "{said}");
        for left in ["divider.kicad_prl: ", "_autosave-divider.kicad_sch: "] {
            assert!(lines[1].contains(left), "{left} in {said}");
        }
        assert!(lines[1].contains("is local KiCad state"), "{said}");
        assert!(lines[2].starts_with("read only: "), "{said}");
        assert!(session.bytes_of("electronics/divider.kicad_prl").is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
