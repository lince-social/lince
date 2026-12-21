//! **Edit in IDE**: a member of the open project — a `firmware/…` file or any other text source —
//! opened as a tab of the IDE Castle with no file grant (Devices 14, Authoring).
//!
//! The tab's document is keyed `ailuros:<project>/<path>` ([`key`]). Its text is read from the
//! session's staged bytes ([`Session::bytes_of`]) when the tab opens, and again when the project
//! opens after a restart restored the tab. Ctrl+S or the IDE's `Save` sends the editors'
//! [`SAVE_DOCUMENT`](editor::SAVE_DOCUMENT); this module publishes the text as that member's new
//! bytes through one guarded journal edit ([`Edit::Source`]), which Undo and Redo take back and
//! forward like any other, and `Save revision` writes it with the rest of the project.
//! Only a member staged as a source is written: evidence, references and derived files are
//! refused by name. A project that is not open here saves nothing and says so.
//!
//! The IDE takes part in the session's one selection. Showing a member's tab selects that source
//! in every view of the project, and selecting a source anywhere shows its tab in every IDE that
//! has it open.

use std::cell::RefCell;
use std::rc::{Rc, Weak};
use std::sync::Arc;

use lince_ailuros_package::Role;
use lince_ailuros_project::ProjectId;
use lince_ailuros_project::objects::{ObjectKey, ObjectRef};
use lince_ailuros_project::session::{Edit, Session};
use lince_components::editor::{self, DocStore, OwnDocuments, SaveDocument};
use lince_content::reactive::RtExt;
use lince_content::rows::NodeIdx;
use lince_content::vocab::ItemId;
use lince_content::world::World;
use lince_controls::look;

use super::{Castle, Sessions, Shared, describe, group, project, refusal, shared_of};

/// The document key of member `path` of `project`: the project's id with `%` and `/` escaped, so
/// the first `/` after the scheme ends it.
pub(crate) fn key(project: &ProjectId, path: &str) -> String {
    let id = project.0.replace('%', "%25").replace('/', "%2F");
    format!("{}{id}/{path}", editor::PROJECT_MEMBER)
}

/// The project and member path a document key names, when it names one.
pub(crate) fn parse(key: &str) -> Option<(ProjectId, String)> {
    if !editor::is_project_member(key) {
        return None;
    }
    let (id, path) = key.strip_prefix(editor::PROJECT_MEMBER)?.split_once('/')?;
    Some((ProjectId(unescape(id)), path.to_owned()))
}

fn unescape(id: &str) -> String {
    let mut out = String::with_capacity(id.len());
    let mut rest = id;
    while let Some(at) = rest.find('%') {
        out.push_str(&rest[..at]);
        let tail = &rest[at..];
        if let Some(after) = tail.strip_prefix("%25") {
            out.push('%');
            rest = after;
        } else if let Some(after) = tail.strip_prefix("%2F") {
            out.push('/');
            rest = after;
        } else {
            out.push('%');
            rest = &tail[1..];
        }
    }
    out.push_str(rest);
    out
}

/// The text of member `path`: its staged bytes as UTF-8, or why it has none.
pub(crate) fn text_in(session: &Session, path: &str) -> Result<String, String> {
    let bytes = session
        .bytes_of(path)
        .ok_or_else(|| format!("{path} is not in {} any more", session.display()))?;
    String::from_utf8(bytes.to_vec()).map_err(|_| format!("{path} is not UTF-8 text"))
}

/// Publishes `text` as the new bytes of member `path` through the session's one guarded journal
/// edit ([`Edit::Source`]: previewed, then applied, so it joins Undo and Redo like every other
/// edit): true when they changed, false when the member already holds them. Refused, with nothing
/// written, for a path that is not a source member, bytes its family refuses and a conflict.
pub(crate) fn stage_in(session: &mut Session, path: &str, text: &str) -> Result<bool, String> {
    match session.sources().get(path).map(|s| s.role == Role::Source) {
        None => return Err(format!("{path} is no longer in {}", session.display())),
        Some(false) => {
            return Err(format!(
                "{path} is not an editable source; only sources are edited, and evidence, \
                 references and generated files keep their bytes"
            ));
        }
        Some(true) => {}
    }
    if session.bytes_of(path) == Some(text.as_bytes()) {
        return Ok(false);
    }
    let edit = Edit::Source {
        path: path.to_owned(),
        bytes: text.as_bytes().to_vec(),
    };
    let preview = session.preview(&edit).map_err(|e| refusal("Save", &e))?;
    if !preview.conflicts.is_empty() {
        let each = preview
            .conflicts
            .iter()
            .map(|c| c.to_string())
            .collect::<Vec<_>>()
            .join("; ");
        return Err(format!("nothing was written: {each}"));
    }
    session.apply(preview).map_err(|e| refusal("Save", &e))?;
    Ok(true)
}

/// The member a selection names: a source by its path, an experiment by its recipe.
fn member_of(shared: &Shared) -> Option<String> {
    let selected = shared.selected()?;
    holding(&shared.session.borrow(), &selected.key)
}

/// The member with text that holds `key`, so the IDE shows the source of whatever is selected in
/// any view: a source itself; the recipe of an experiment or of its result; the board of a pad;
/// the sheet that declares a pin's symbol (what the timeline and the circuit views select); the
/// bench layout of a contact; the bindings of a port; the dependency inventory. A placement,
/// definition or unit is a scene object with no source of its own, so the IDE keeps its tab.
fn holding(session: &Session, key: &ObjectKey) -> Option<String> {
    let held = |path: String| session.bytes_of(&path).is_some().then_some(path);
    match key {
        ObjectKey::Source { path } => held(path.clone()),
        ObjectKey::Experiment { id } | ObjectKey::Result { experiment: id, .. } => {
            held(format!("experiments/{id}.json"))
        }
        ObjectKey::BoardPad { board, .. } => held(board.clone()),
        ObjectKey::SheetPin { .. } => session.sheet_member(key),
        ObjectKey::Contact { .. } => held("bench/layout.json".to_owned())
            .or_else(|| held("bench/contacts.csv".to_owned())),
        ObjectKey::Port { .. } => held("assembly/bindings.json".to_owned()),
        ObjectKey::Dependency { .. } => held("requirements/dependencies.json".to_owned()),
        _ => None,
    }
}

/// The editors' document store, once the Program's components are installed.
fn docs(w: &World) -> Option<Rc<DocStore>> {
    w.ext::<crate::store::Placing>()
        .map(|p| p.components.docs.clone())
}

/// What a member's document reads when it opens: `None` while its project is not open here.
fn text_of(w: &World, key: &str) -> Option<Result<String, String>> {
    let (project, path) = parse(key)?;
    let shared = shared_of(w, &project)?;
    let text = text_in(&shared.session.borrow(), &path);
    Some(text)
}

/// Gives members their text, hears their saves and the IDE's shown tab. Once per World, with the
/// sessions extension.
pub(crate) fn install(w: &mut World) {
    w.set_ext(Rc::new(OwnDocuments(Rc::new(|w: &mut World, key: &str| {
        text_of(w, key)
    }))));
    w.set_ext(Rc::new(lince_ide::TabShown(Rc::new(
        |w: &mut World, _ide: ItemId, source: &str| shown(w, source),
    ))));
    let (root, save) = (w.rt.root(), w.rt.event_name(editor::SAVE_DOCUMENT));
    w.within(root, |w| {
        w.listen(save, |w, msg| {
            if let Some(s) = msg.payload.downcast_ref::<SaveDocument>()
                && parse(&s.key).is_some()
            {
                saved(w, &s.key, &s.text);
            }
        });
    });
}

/// Project `shared` opened here: a member tab restored before it reads its text now, and the IDE
/// follows the project's selection from now on.
pub(crate) fn opened(w: &mut World, shared: &Rc<Shared>) {
    if let Some(docs) = docs(w) {
        let prefix = key(&shared.project, "");
        for (k, doc) in docs.own(&prefix) {
            if !doc.borrow().loading() {
                continue;
            }
            match text_of(w, &k) {
                Some(Ok(text)) => editor::fill(w, &doc, &text),
                Some(Err(why)) => editor::set_status(w, &docs, &k, Some(Arc::from(why))),
                None => {}
            }
        }
    }
    follow(w, Rc::downgrade(shared), shared.turn);
}

/// Every IDE showing a tab of the selected member shows it, once per new selection.
fn follow(
    w: &mut World,
    weak: Weak<Shared>,
    turn: lince_content::reactive::Signal<u64>,
) {
    let last = Rc::new(RefCell::new(String::new()));
    let root = w.rt.root();
    w.within(root, |w| {
        w.effect(move |w| {
            let _ = w.get(turn);
            let Some(shared) = weak.upgrade() else {
                return;
            };
            let Some(path) = member_of(&shared) else {
                return;
            };
            let k = key(&shared.project, &path);
            if *last.borrow() == k {
                return;
            }
            last.borrow_mut().clone_from(&k);
            w.untrack(|w| crate::ide::follow(w, &k));
        });
    });
}

/// An IDE showed tab `source`: a member's selects it in every view of its project.
fn shown(w: &mut World, source: &str) {
    let Some((project, path)) = parse(source) else {
        return;
    };
    let Some(shared) = shared_of(w, &project) else {
        return;
    };
    if member_of(&shared).as_deref() == Some(path.as_str()) {
        return;
    }
    if let Ok(object) = ObjectRef::source(&project, &path) {
        shared.select(w, Some(object));
    }
}

/// A member's document was saved: its text is staged, and the editors and the project's views
/// say what happened.
fn saved(w: &mut World, key: &str, text: &Arc<str>) {
    let result = stage(w, key, text);
    if let Some(docs) = docs(w) {
        if result.is_ok()
            && let Some(doc) = docs.doc(key)
        {
            editor::mark_saved(w, &doc, text);
        }
        editor::saved(w, &docs, key, result.clone().map(|_| ()).map_err(Arc::from));
    }
    let Some((project, path)) = parse(key) else {
        return;
    };
    let message = match result {
        Ok(true) => format!(
            "Staged {path} from the IDE as one edit: Undo takes it back. Save revision writes it \
             into the project file."
        ),
        Ok(false) => format!("{path} is unchanged; the IDE's save staged nothing."),
        Err(why) => format!("The IDE's save of {path} was refused: {why}"),
    };
    say_to(w, &project, message);
}

fn stage(w: &mut World, key: &str, text: &str) -> Result<bool, String> {
    let (id, path) = parse(key).ok_or("not a project member")?;
    let shared = shared_of(w, &id).ok_or_else(|| {
        format!("{} is not open here; open the project, then save again", id.0)
    })?;
    let changed = stage_in(&mut shared.session.borrow_mut(), &path, text)?;
    if changed {
        *shared.work.contents.borrow_mut() = project::staged_contents(&shared.session.borrow());
        shared.changed(w);
    }
    Ok(changed)
}

/// Every view of `project` says `message`.
fn say_to(w: &mut World, project: &ProjectId, message: String) {
    let Some(sessions) = w.ext::<Sessions>() else {
        return;
    };
    let views: Vec<Rc<Castle>> = sessions
        .views
        .borrow()
        .iter()
        .filter(|v| !v.gone.get())
        .cloned()
        .collect();
    for view in views {
        let shows = view.shared(w).is_some_and(|s| s.project == *project);
        if shows {
            view.say(w, message.clone());
        }
    }
}

/// The `Edit in IDE` group: the selected member opens as an IDE tab.
pub(crate) fn controls(w: &mut World, body: NodeIdx, view: &Rc<Castle>) {
    let section = group(w, body, "Edit in IDE");
    let row = look::wrap_row(w, section);
    let v = view.clone();
    look::button(w, row, "Edit in IDE", move |w| {
        let Some(shared) = v.shared(w) else {
            return v.say(w, "Open or start a project first.");
        };
        let Some(path) = member_of(&shared) else {
            let what = shared
                .selected()
                .map(|o| describe(&o))
                .unwrap_or_else(|| "nothing".to_owned());
            return v.say(
                w,
                format!(
                    "Select a source first (Select source in the Project group); {what} is \
                     selected, which is no member with text."
                ),
            );
        };
        let blocked = {
            let session = shared.session.borrow();
            session.sources().get(&path).is_some_and(|member| {
                member.role != Role::Source
                    || lince_ailuros_project::material_evidence::elastic_record(&path)
                    || !session.registry().support(&path, &member.bytes).writable()
            })
        };
        if blocked {
            return v.say(w, format!("{path} is read-only. Inspect it in Project contents."));
        }
        if let Err(why) = text_in(&shared.session.borrow(), &path) {
            return v.say(w, why);
        }
        let name = path.rsplit('/').next().unwrap_or(&path).to_owned();
        crate::ide::open_tab(w, &key(&shared.project, &path), &name);
        v.say(
            w,
            format!(
                "Opened {path} in the IDE, read from this project with no file grant. Saving \
                 there stages it here; Save revision writes it."
            ),
        );
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_ailuros_project::session::Seed;

    #[test]
    fn a_member_key_names_its_project_and_path_whatever_the_project_is_called() {
        for id in ["Head", "a/b", "50%/x", "%2F"] {
            let project = ProjectId(id.to_owned());
            let k = key(&project, "firmware/head-2/src/main.rs");
            assert!(editor::is_project_member(&k), "{k}");
            assert_eq!(
                parse(&k),
                Some((project, "firmware/head-2/src/main.rs".to_owned())),
                "{k}"
            );
        }
        assert_eq!(parse("file:0123/main.rs"), None);
        assert_eq!(parse("ailuros:Head/"), None);
    }

    /// The IDE reads a member's staged bytes, and its save publishes the new text as that member's
    /// bytes, in the same session `Save revision` writes, as one edit Undo takes back and Redo
    /// puts again. A save of the same text stages nothing, and a member that is no source, or no
    /// longer there, is refused with nothing staged.
    /// Whatever is selected in any view names the member the IDE shows: a pin the timeline or a
    /// circuit view selects opens the sheet that declares its symbol, a contact the bench layout,
    /// a result its recipe; a scene placement opens nothing.
    #[test]
    fn a_selection_in_any_view_names_the_source_the_ide_shows() {
        let example = super::super::validated(
            super::super::EXAMPLE.to_vec(),
            super::super::EXAMPLE_NAME,
        )
        .expect("the published example");
        let session = &example.session;
        let sheet = "electronics/divider.kicad_sch";
        let drawing = super::super::circuit::sheet(session).unwrap();
        let symbol = drawing.terminal("J1.2").unwrap().symbol.as_str();
        let pin = ObjectKey::SheetPin {
            sheet_path: "/".into(),
            symbol: symbol.into(),
            pin: "2".into(),
        };
        assert_eq!(holding(session, &pin).as_deref(), Some(sheet));
        let elsewhere = ObjectKey::SheetPin {
            sheet_path: "/".into(),
            symbol: "no-such-symbol".into(),
            pin: "1".into(),
        };
        assert_eq!(holding(session, &elsewhere), None);
        let contact = ObjectKey::Contact { hole: "A2".into() };
        assert!(
            holding(session, &contact).is_some_and(|p| p.starts_with("bench/")),
            "a contact opens the bench's own source"
        );
        let result = ObjectKey::Result {
            experiment: "divider".into(),
            digest: "x".into(),
        };
        let recipe = holding(session, &result);
        assert_eq!(
            recipe.is_some(),
            session.bytes_of("experiments/divider.json").is_some()
        );
        let source = ObjectKey::Source { path: sheet.into() };
        assert_eq!(holding(session, &source).as_deref(), Some(sheet));
        let placement = ObjectKey::Placement(lince_scene::ids::SlotId::generate());
        assert_eq!(holding(session, &placement), None, "a scene object has no source");
    }

    #[test]
    fn a_saved_member_is_staged_in_its_session_and_only_a_source_is_written() {
        let (mut session, _) = Session::new_project("Members", Seed::Sheet).expect("a project");
        let path = session
            .sources()
            .iter()
            .find(|(path, s)| path.ends_with("fp-lib-table") && s.role == Role::Source)
            .map(|(path, _)| path.clone())
            .expect("a text source");
        let before = text_in(&session, &path).expect("it reads as text");
        assert_eq!(stage_in(&mut session, &path, &before), Ok(false));
        let edited = format!("\n{before}");
        assert_eq!(stage_in(&mut session, &path, &edited), Ok(true));
        assert_eq!(session.bytes_of(&path), Some(edited.as_bytes()));
        assert_eq!(text_in(&session, &path), Ok(edited.clone()));
        session.undo().expect("the IDE's save is one undoable edit");
        assert_eq!(session.bytes_of(&path), Some(before.as_bytes()), "Undo takes it back");
        session.redo().expect("and Redo puts it again");
        assert_eq!(text_in(&session, &path), Ok(edited));

        let missing = stage_in(&mut session, "electronics/none.kicad_sch", "x");
        assert!(missing.is_err_and(|why| why.contains("no longer")));
        session
            .stage_derived(
                "electronics/out.net",
                b"net".to_vec(),
                vec![path.clone()],
                "test 1".to_owned(),
            )
            .expect("a derived member");
        let derived = stage_in(&mut session, "electronics/out.net", "edited");
        assert!(derived.is_err_and(|why| why.contains("not an editable source")));
        assert_eq!(session.bytes_of("electronics/out.net"), Some(&b"net"[..]));
    }
}
