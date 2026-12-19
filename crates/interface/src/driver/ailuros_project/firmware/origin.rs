//! **Export firmware folder**, and Karma's device records coming back to the project it came from
//! (Ailuros 14, "authorized installation and enrollment").
//!
//! - [`controls`]: `Export firmware folder` asks the picker for a write grant over a folder the
//!   builder chooses, and [`granted`] writes the selected controller's firmware project into it
//!   through that grant ([`lince_ailuros::firmware::origin::export`]): never `build/`, never a
//!   credential, nothing over an existing file, and `.lince/origin.json` last, so only a whole
//!   export names its project.
//! - [`from_karma`]: when Karma installs an image or enrolls a unit from such a folder, its record
//!   is staged into the open project through `Edit::Source`, undoable, only when the project's id
//!   and the placement match the folder's origin ([`record_in`]). A folder exported at an older
//!   revision still stages, and the record names that revision. Anything else stays in Karma,
//!   labelled "not part of a project". A record never enables anything.

use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::Arc;

use lince_ailuros::firmware::Controller;
use lince_ailuros::firmware::origin::{self, Origin, ProjectRecord};
use lince_ailuros_project::ProjectId;
use lince_ailuros_project::session::{Edit, Session};
use lince_content::bus::SaveOutcome as Written;
use lince_content::rows::NodeIdx;
use lince_content::world::World;
use lince_controls::look;
use lince_life::karma::firmware::ProjectRecords;
use serde_json::Value as J;

use super::super::{Ask, Castle, caption};
use super::{controllers, current};

/// Lets Karma hand its device records to the open projects ([`from_karma`]).
pub(crate) fn register(w: &mut World) {
    if w.ext::<ProjectRecords>().is_none() {
        w.set_ext(Rc::new(ProjectRecords(from_karma)));
    }
}

/// The files one export of `controller` writes, by their path inside the granted folder, the
/// origin last: the project, its saved revision and the placement.
pub(crate) fn export_files(
    session: &Session,
    controller: &Controller,
) -> Result<Vec<(String, Vec<u8>)>, String> {
    let sources: BTreeMap<String, Vec<u8>> = session
        .sources()
        .iter()
        .map(|(path, staged)| (path.clone(), staged.bytes.clone()))
        .collect();
    let revision = session.base().map(ToString::to_string);
    origin::export(
        controller,
        &sources,
        &session.project().to_string(),
        revision.as_deref(),
    )
}

/// `Export firmware folder`, mounted with the firmware controls.
pub(super) fn controls(w: &mut World, section: NodeIdx, view: &Rc<Castle>) {
    register(w);
    let row = look::wrap_row(w, section);
    let v = view.clone();
    look::button(w, row, "Export firmware folder", move |w| {
        register(w);
        let Some(shared) = v.shared(w) else {
            return v.say(w, "Open or start a project first.");
        };
        if let Err(why) = current(&shared) {
            return v.say(w, why);
        }
        super::super::pick(w, v.item, Ask::ExportFolder);
    });
    caption(
        w,
        section,
        "Export firmware folder writes the selected controller's Cargo project and \
         .lince/origin.json into a folder you grant. Karma's installation and enrollment records \
         of that folder come back here only while this project is open and its id and placement \
         match. A record enables nothing.",
    );
}

/// A folder grant arrived for `Export firmware folder`: the export is written through it, one file
/// after another, the origin last. A file already there stops it before anything is overwritten.
pub(crate) fn granted(w: &mut World, view: &Rc<Castle>, source: &str, name: &str) {
    register(w);
    let Some(shared) = view.shared(w) else {
        return view.say(w, "Open or start a project before exporting its firmware.");
    };
    let (_, controller) = match current(&shared) {
        Ok(found) => found,
        Err(why) => return view.say(w, why),
    };
    let files = match export_files(&shared.session.borrow(), &controller) {
        Ok(files) => files,
        Err(why) => return view.say(w, format!("Nothing was exported: {why}")),
    };
    view.say(w, format!("Exporting {} into {name} through its grant…", controller.path("")));
    let folder = Rc::new((source.to_owned(), name.to_owned()));
    write_next(w, view.clone(), folder, Rc::new(files), 0);
}

/// Writes export file `at` through the folder grant, and the next once it is accepted.
fn write_next(
    w: &mut World,
    view: Rc<Castle>,
    folder: Rc<(String, String)>,
    files: Rc<Vec<(String, Vec<u8>)>>,
    at: usize,
) {
    let Some((path, bytes)) = files.get(at) else {
        return view.say(
            w,
            format!(
                "Exported {} file(s) into {}, {} last. Karma's records of that folder come back \
                 to this project while it is open.",
                files.len(),
                folder.1,
                origin::FILE
            ),
        );
    };
    let id = w.save_file(&format!("{}/{path}", folder.0), Arc::from(bytes.as_slice()), None);
    let path = path.clone();
    w.on_saved(id, move |w, written| {
        let why = match written {
            Written::Accepted { .. } => return write_next(w, view, folder, files, at + 1),
            Written::Changed(why) | Written::Refused(why) | Written::Failed(why) => why,
        };
        view.say(
            w,
            format!(
                "The export stopped at {path}: {why}. Nothing was overwritten, and no origin was \
                 written, so that folder names no project."
            ),
        );
    });
}

/// Karma's record (`{"origin", "record"}`), staged into the open project its folder was exported
/// from: where it went, or why it stays in Karma.
fn from_karma(w: &mut World, answer: &J) -> Result<String, String> {
    let origin = origin_of(answer)?;
    let shared = super::super::shared_of(w, &ProjectId(origin.project.clone()))
        .ok_or_else(|| format!("project {} is not open here", origin.project))?;
    let path = record_in(&mut shared.session.borrow_mut(), answer)?;
    *shared.work.contents.borrow_mut() =
        super::super::project::staged_contents(&shared.session.borrow());
    shared.changed(w);
    Ok(format!(
        "staged in the open project as {path}, undoable, for the folder exported at {}",
        origin
            .revision
            .as_deref()
            .map_or("an unsaved state".to_owned(), |r| format!("revision {r}"))
    ))
}

/// The folder's origin, read as its own file would be.
fn origin_of(answer: &J) -> Result<Origin, String> {
    let bytes = serde_json::to_vec(answer.get("origin").ok_or("the record names no origin")?)
        .map_err(|e| e.to_string())?;
    Origin::read(&bytes)
}

/// Stages Karma's record (`{"origin", "record"}`) in `session` through `Edit::Source`, when the
/// session is the origin's project and the placement still has that folder; the path it took.
/// Refused, with nothing staged, otherwise, and for a record that is not that origin's or that
/// carries an access state, a grant or a credential.
pub(crate) fn record_in(session: &mut Session, answer: &J) -> Result<String, String> {
    let origin = origin_of(answer)?;
    let all = controllers(session)?;
    let controller = origin
        .matches(&session.project().to_string(), all.all())?
        .clone();
    let text = answer
        .get("record")
        .and_then(J::as_str)
        .ok_or("the answer carries no record")?;
    let record = ProjectRecord::read(text.as_bytes())?;
    record.of(&origin)?;
    let path = record.path(&controller);
    let bytes = record.bytes()?;
    if session.bytes_of(&path) == Some(bytes.as_slice()) {
        return Ok(path);
    }
    let what = format!("Keep the {} record", record.what());
    let edit = Edit::Source {
        path: path.clone(),
        bytes,
    };
    let preview = session
        .preview(&edit)
        .map_err(|e| super::super::refusal(&what, &e))?;
    if let Some(conflict) = preview.conflicts.first() {
        return Err(format!("{what} was not applied: {conflict}"));
    }
    session
        .apply(preview)
        .map_err(|e| super::super::refusal(&what, &e))?;
    Ok(path)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use lince_ailuros_package::write::Expectation;
    use lince_ailuros_project::connectors;
    use lince_ailuros_project::objects::ObjectKey;
    use lince_ailuros_project::session::Seed;
    use serde_json::json;

    /// A controller with its Rust firmware added, as `Define connector` (02) and `Add Rust
    /// firmware` leave it. Also the bench's firmware identity test's project (03).
    pub(crate) fn project() -> (Session, Controller) {
        use lince_ailuros_project::connectors::{Change, Connector, Exact, Frame, Gender};
        let (mut session, _) = Session::new_project("Bench", Seed::Sheet).expect("a project");
        let project = session.project().clone();
        let (design, placed) =
            super::super::super::placements::place_in(&mut session, &project, None, "Head", 1)
                .expect("a placement");
        let ObjectKey::Definition(design) = design.key else {
            panic!("a design")
        };
        let ObjectKey::Placement(slot) = placed[0].key else {
            panic!("a placement")
        };
        let zero = Exact(lince_scene::doc::Decimal {
            mantissa: 0,
            scale: 0,
        });
        let evidence = connectors::Evidence {
            source: "controller datasheet".to_owned(),
            revision: 1,
        };
        let edit = Edit::Connector(Change::Define(Connector {
            design,
            name: "J1".to_owned(),
            gender: Gender::Plug,
            keyed: true,
            mechanics: Default::default(),
            terms: Default::default(),
            frame: Frame {
                origin: [zero; 3],
                turn: [zero; 3],
            },
            contacts: connectors::parse_contacts("1 IO9 gpio; 2 GND return", &evidence)
                .expect("the contacts read"),
        }));
        let preview = session.preview(&edit).expect("the edit previews");
        session.apply(preview).expect("the connector is defined");
        let controller =
            super::super::add_in(&mut session, slot, &slot.to_string(), "Head").expect("added");
        (session, controller)
    }

    /// Writes `files` under `root` as the folder grant would.
    fn write(root: &std::path::Path, files: &[(String, Vec<u8>)]) {
        for (path, bytes) in files {
            let at = root.join(path);
            std::fs::create_dir_all(at.parent().unwrap()).unwrap();
            std::fs::write(at, bytes).unwrap();
        }
    }

    /// Ailuros 14, from export to match to staged to undo, on a builder's own controller. The
    /// saved project exports its firmware folder with `.lince/origin.json` last, naming the
    /// project, the placement and revision 1. The project then moves on to revision 2. Karma reads
    /// that folder's origin and records an installation and an enrollment as its adapter does;
    /// each is staged through `Edit::Source` as `firmware/<folder>/installation.json` and
    /// `enrollment.json`, naming revision 1, and `undo` takes each away again. Another project,
    /// another placement and a record carrying an access state stage nothing.
    #[test]
    fn karma_records_of_an_exported_folder_stage_into_their_project_and_undo() {
        let (mut session, controller) = project();
        let dir = tempfile::tempdir().unwrap();
        session
            .save_revision(&dir.path().join("Bench.ailuros"), Expectation::absent())
            .expect("revision 1");
        let revision_1 = session.base().expect("saved").to_string();

        // Export: the controller's sources, the origin last, nothing of `build/`.
        let files = export_files(&session, &controller).expect("an export");
        assert_eq!(files.last().map(|(p, _)| p.as_str()), Some(origin::FILE));
        assert!(files.iter().any(|(p, _)| p == "Cargo.toml"));
        assert!(files.iter().all(|(p, _)| !p.starts_with("build/")));
        let folder = tempfile::tempdir().unwrap();
        write(folder.path(), &files);

        // The project moves on: a new source, saved as revision 2.
        super::super::stage_in(
            &mut session,
            vec![(controller.path("src/extra.rs"), b"// later\n".to_vec())],
            "Edit",
        )
        .unwrap();
        session
            .save_revision(&dir.path().join("Bench-2.ailuros"), Expectation::absent())
            .expect("revision 2");
        assert_ne!(session.base().unwrap().to_string(), revision_1);

        // Karma: the folder's origin, read from disk, and the records its adapter makes.
        let found = origin::read_folder(folder.path()).unwrap().expect("an origin");
        assert_eq!(found.project, session.project().to_string());
        assert_eq!(found.placement, controller.placement);
        assert_eq!(found.revision.as_deref(), Some(revision_1.as_str()));
        let answer = |record: ProjectRecord| {
            json!({
                "origin": found,
                "record": String::from_utf8(record.bytes().unwrap()).unwrap(),
            })
        };
        // What a verified installation answers: read back unchanged and seen starting.
        let verified = lince_ailuros::project::Installation {
            chip: "esp32c3".to_owned(),
            mac: "12:34:56:78:9a:bc".to_owned(),
            fingerprint: "f1".to_owned(),
            images: vec![(0x10000, "d1".to_owned())],
            started: Some("I (45) boot: Loaded app from partition at offset 0x10000".to_owned()),
        };
        let installed = origin::installation(
            &found,
            &verified,
            origin::board_revision(folder.path()).unwrap(),
            origin::Said {
                authorized: "the probed ESP 12:34:56:78:9a:bc and the compiled image f1",
                evidence: "image f1 read back unchanged at 0x10000 and seen starting",
                at: "2026-12-18T00:00:00Z",
            },
        );
        let enrolled = origin::enrollment(
            &found,
            origin::board_revision(folder.path()).unwrap(),
            "e_a",
            1,
            "pk-a",
            origin::Said {
                authorized: "this Cell's own Karma access, asked from this program",
                evidence: "key pk-a saved as device e_a at revision 1, its access disabled",
                at: "2026-12-18T00:00:01Z",
            },
        );

        // Staged, undoable, naming the revision the folder was exported at. A device record is
        // no firmware source: every result stays as current as it was.
        let before = super::super::sources_now(&session, &controller);
        let path = record_in(&mut session, &answer(installed.clone())).expect("staged");
        assert_eq!(path, controller.path(origin::INSTALLATION_FILE));
        let kept = ProjectRecord::read(session.bytes_of(&path).unwrap()).unwrap();
        assert_eq!(kept, installed);
        let origin::ProjectRecord::Installation(kept) = kept else {
            panic!("an installation")
        };
        assert_eq!(kept.revision.as_deref(), Some(revision_1.as_str()));
        let enrolled_at = record_in(&mut session, &answer(enrolled.clone())).expect("staged");
        assert_eq!(enrolled_at, controller.path(origin::ENROLLMENT_FILE));
        assert_eq!(
            ProjectRecord::read(session.bytes_of(&enrolled_at).unwrap()).unwrap(),
            enrolled
        );
        assert_eq!(super::super::sources_now(&session, &controller), before);
        assert!(export_files(&session, &controller)
            .unwrap()
            .iter()
            .all(|(p, _)| !origin::is_device_record(p)));

        session.undo().expect("the enrollment record undoes");
        assert!(session.bytes_of(&enrolled_at).is_none());
        assert!(session.bytes_of(&path).is_some());
        session.undo().expect("the installation record undoes");
        assert!(session.bytes_of(&path).is_none());

        // Another project, another placement, an access state: nothing is staged.
        let mut elsewhere = answer(installed.clone());
        elsewhere["origin"]["project"] = json!("another-project");
        assert!(record_in(&mut session, &elsewhere).unwrap_err().contains("not the open one"));
        let mut moved = answer(installed.clone());
        moved["origin"]["placement"] = json!("another-placement");
        assert!(record_in(&mut session, &moved).is_err());
        let mut enabling = answer(installed);
        let text = enabling["record"].as_str().unwrap().replacen(
            "\"chip\"",
            "\"enabled\": true,\n  \"chip\"",
            1,
        );
        enabling["record"] = json!(text);
        assert!(record_in(&mut session, &enabling).unwrap_err().contains("enables nothing"));
        assert!(session.bytes_of(&path).is_none());
        assert!(session.bytes_of(&enrolled_at).is_none());
    }
}
