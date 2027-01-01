use super::*;
use lince_controls::look;
use lince_journal::{Sender, temporary::KEY};
use std::{cell::Cell, sync::Mutex, time::Duration};

struct Controller {
    writer: Arc<Mutex<Sender>>,
    saving: Cell<Option<Pid>>,
}

pub(crate) fn install(w: &mut World, writer: Sender) {
    w.set_ext(Rc::new(lince_component_hosts::TemporaryWorkspaceControls(
        |w, parent| mount(w, parent, true),
    )));
    w.set_ext(Rc::new(Controller {
        writer: Arc::new(Mutex::new(writer)),
        saving: Default::default(),
    }));
}

pub(crate) fn is(w: &World, pid: Pid) -> bool {
    w.ext::<Shared>().is_some_and(|sh| {
        sh.feed
            .borrow()
            .workspaces
            .iter()
            .any(|s| s.pid == pid && s.temporary)
    })
}

pub(super) fn closing(w: &mut World, pid: Pid) -> bool {
    if w.ext::<Controller>()
        .is_some_and(|c| c.saving.get() == Some(pid))
    {
        w.notices.push("Wait until Keep workspace finishes.".into());
        return false;
    }
    true
}

fn create(feed: &mut Feed) -> Option<(Pid, Vec<SceneOp>)> {
    named(feed, "Temporary workspace")
}

pub(super) fn named(feed: &mut Feed, name: &str) -> Option<(Pid, Vec<SceneOp>)> {
    let (pid, mut ops) = feed.create(name)?;
    let SceneOp::AddWorkspace(new) = ops.first_mut()? else {
        return None;
    };
    new.settings.push((KEY.into(), Value::Bool(true)));
    feed.workspaces.last_mut()?.temporary = true;
    Some((pid, ops))
}

fn open(w: &mut World, sh: &Shared) {
    let Some((pid, ops)) = create(&mut sh.feed.borrow_mut()) else {
        w.notices
            .push("No more workspaces fit on this desktop.".into());
        return;
    };
    show(w, sh, pid, ops, false);
}

fn add_preset(feed: &mut Feed, ops: &mut [SceneOp]) -> Result<Pid, String> {
    if feed.workspaces.len() >= crate::spaces::MAX_PLACED {
        return Err("No more workspaces fit on this desktop.".into());
    }
    let Some(SceneOp::AddWorkspace(new)) = ops.first_mut() else {
        return Err("Missing workspace in the selected example.".into());
    };
    let pid = new.workspace.pid;
    new.workspace.order = feed.workspaces.len() as i32;
    new.settings.retain(|(key, _)| &**key != "canvas.workspace-id");
    new.settings.push((KEY.into(), Value::Bool(true)));
    let mut scene = Scene::new();
    for op in ops {
        scene.apply(op).map_err(|e| e.to_string())?;
    }
    let saved = Saved::of(&scene, &scene.workspaces[&pid]);
    feed.workspaces.push(saved);
    Ok(pid)
}

pub(super) fn preview(w: &mut World, mut ops: Vec<SceneOp>) {
    let Some(sh) = w.ext::<Shared>() else { return };
    let result = add_preset(&mut sh.feed.borrow_mut(), &mut ops);
    match result {
        Ok(pid) => show(w, &sh, pid, ops, true),
        Err(error) => w.notices.push(error.into()),
    }
}

fn show(w: &mut World, sh: &Shared, pid: Pid, ops: Vec<SceneOp>, preview: bool) {
    let adder = sh.adder.clone();
    let output = w.location.output;
    place_created(
        w,
        &sh.adder,
        ops,
        Box::new(move |w, stage| {
            if stage.is_some() {
                adder.show(pid, None, Some(output));
                if preview {
                    w.set_edit_mode(false);
                }
                w.notices.push("Temporary workspace. Closing discards the layout. Record edits, files and app changes still persist.".into());
            }
        }),
    );
    set_workspaces(w, sh);
}

fn save(writer: Arc<Mutex<Sender>>, pid: Pid) -> Result<(), String> {
    let mut writer = writer.lock().map_err(|_| "The journal is unavailable.")?;
    writer
        .flush_blocking(Duration::from_secs(5))
        .map_err(|_| "The journal could not confirm the previous changes.")?;
    let result = writer.keep_temporary(pid);
    while !writer.pump() {
        std::thread::sleep(Duration::from_millis(1));
    }
    result
        .recv()
        .map_err(|_| "The journal closed while keeping the workspace.")?
}

fn kept(w: &mut World, pid: Pid, result: Result<(), String>) {
    if let Some(controller) = w.ext::<Controller>() {
        controller.saving.set(None);
    }
    if let Err(message) = result {
        w.notices
            .push(format!("The workspace remains temporary. {message}").into());
        return;
    }
    let Some(sh) = w.ext::<Shared>() else { return };
    {
        let mut feed = sh.feed.borrow_mut();
        if let Some(space) = feed.workspaces.iter_mut().find(|s| s.pid == pid) {
            space.temporary = false;
            space.file_status = "Journal saved. Preparing the Lingua file.".into();
        }
        feed.show_config();
        if let Some(files) = &feed.config_files {
            files.save();
        }
    }
    set_workspaces(w, &sh);
    w.notices
        .push("Workspace kept. Future edits will be saved.".into());
}

fn keep(w: &mut World, pid: Pid) {
    let Some(controller) = w.ext::<Controller>() else {
        return;
    };
    if controller.saving.get().is_some() {
        w.notices.push("Another workspace is being saved.".into());
        return;
    }
    let Some((rt, _)) = crate::canvas_host::inspector::backend(w) else {
        w.notices
            .push("Unlock the desktop before keeping the workspace.".into());
        return;
    };
    controller.saving.set(Some(pid));
    let writer = controller.writer.clone();
    let poster = w.poster();
    rt.spawn_blocking(move || {
        let result = save(writer, pid);
        poster.post(move |w| kept(w, pid, result));
    });
}

fn discard_current(w: &mut World, sh: &Shared, pid: Pid) {
    if !closing(w, pid) {
        return;
    }
    let next = {
        let feed = sh.feed.borrow();
        feed.workspaces
            .iter()
            .position(|space| space.pid == pid)
            .and_then(|index| feed.neighbour(index as u32))
    };
    let Some(next) = next else {
        w.notices
            .push("Open another workspace before discarding this one.".into());
        return;
    };
    sh.adder.show(next, None, Some(w.location.output));
    discard(w, pid);
}

pub(super) fn controls(w: &mut World, parent: lince_sync::Node) {
    mount(w, parent, false);
}

fn mount(w: &mut World, parent: lince_sync::Node, preview_only: bool) {
    let Some(sh) = w.ext::<Shared>() else { return };
    let item = w.rows.item[parent as usize];
    let settings = sh.components.model().settings;
    let available = move |w: &World| {
        !w.gated() && w.cell_source(item).is_none() && w.ext::<Controller>().is_some()
    };
    w.effect(move |w| {
        w.with(settings, |s| s.workspace_sync.clone());
        let Some(pid) = active(w) else { return };
        if crate::lesson::temporary_workspace(w, pid) { return; }
        let temporary = is(w, pid);
        if preview_only && !temporary {
            return;
        }
        let row = look::wrap_row(w, parent);
        if temporary {
            look::button(w, row, "Keep workspace", move |w| {
                if available(w) && active(w) == Some(pid) && is(w, pid) { keep(w, pid); }
            });
            let shared = sh.clone();
            look::button(w, row, "Discard temporary workspace", move |w| {
                if available(w) && active(w) == Some(pid) && is(w, pid) {
                    discard_current(w, &shared, pid);
                }
            });
            if preview_only {
                lince_sync::note(w, parent, "Closing discards this layout. File and Record edits still persist.");
                return;
            }
            look::button(w, row, "Allow one Record change", move |w| {
                if available(w) && active(w) == Some(pid) && is(w, pid) {
                    w.allow_temporary_crossing();
                    w.notices.push("One Area crossing may edit Records within 30 seconds. Switching workspaces or locking cancels approval.".into());
                }
            });
            lince_sync::note(w, parent, "Closing discards this layout and its undo history. Files, external apps and explicit Record edits still persist. Area changes to Records need approval for each crossing.");
        } else {
            let shared = sh.clone();
            look::button(w, row, "New temporary workspace", move |w| {
                if available(w) && active(w) == Some(pid) { open(w, &shared); }
            });
            lince_sync::note(w, parent, "Temporary layouts stay in memory until you keep or close them. Files, external apps and Record edits still persist.");
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_journal::{Config, DirStorage, JournalCore, recover};
    use lince_scene::Batch;

    #[test]
    fn scale_previews_have_separate_cameras_and_stay_out_of_the_saved_scene() {
        let dir = tempfile::tempdir().unwrap();
        let storage = DirStorage::open(dir.path()).unwrap();
        let (mut journal, _) = JournalCore::open(storage, Config::default(), 0).unwrap();
        let mut feed = Feed::from_scene(
            journal.scene(),
            Pid::NIL,
            crate::commands::table(),
            dir.path().join("test.lingua"),
        );
        let definition = nucleus::canvas::declaration::Definition::parse(include_str!(
            "../../workspaces/Earth.sandbox/Workspace.lingua"
        ))
        .unwrap();
        for group in 1..=2 {
            let (mut ops, _) = crate::canvas_host::checkpoint::fragment::workspace_plan(
                &mut Scene::new(), &definition,
            ).unwrap();
            let pid = add_preset(&mut feed, &mut ops).unwrap();
            let (pushed, result) = journal.push(group, group, &Batch { group, ops });
            result.unwrap();
            assert!(pushed.rejected.is_empty(), "{:?}", pushed.rejected);
            assert_eq!(pushed.persisted, 0);
            assert!(lince_journal::temporary::is(journal.scene(), pid));
            assert!(feed.workspaces.last().unwrap().space.is_some());
        }
        assert_ne!(feed.workspaces[0].canvas_id, feed.workspaces[1].canvas_id);
        assert_ne!(feed.workspaces[0].space, feed.workspaces[1].space);
        assert!(journal.persistent_scene().workspaces.is_empty());
    }

    #[test]
    fn seeded_temporary_workspaces_skip_desktop_history_recovery_and_trash() {
        let dir = tempfile::tempdir().unwrap();
        let storage = DirStorage::open(dir.path()).unwrap();
        let (mut journal, _) = JournalCore::open(storage, Config::default(), 0).unwrap();
        let home = Pid::generate();
        let personal = SceneOp::AddWorkspace(Box::new(NewWorkspace {
            workspace: SavedWorkspace::new(home, "Home", 0),
            settings: vec![],
        }));
        journal.push(1, 1, &Batch::one(personal)).1.unwrap();
        let mut feed = Feed::from_scene(
            journal.scene(),
            home,
            crate::commands::table(),
            dir.path().join("test.lingua"),
        );
        feed.outputs.push(OutputRec::default());
        feed.save_outputs = true;
        feed.workspaces[0].stage = Some(0);
        let (pid, ops) = create(&mut feed).unwrap();
        let (pushed, result) = journal.push(2, 2, &Batch { group: 1, ops });
        result.unwrap();
        assert!(pushed.rejected.is_empty(), "{:?}", pushed.rejected);
        assert_eq!(pushed.persisted, 0);
        assert!(lince_journal::temporary::is(journal.scene(), pid));
        assert!(!journal.scene().workspaces[&pid].z_order.is_empty());
        assert_eq!(journal.persistent_scene().workspaces.len(), 1);

        feed.workspaces[1].stage = Some(1);
        assert!(feed.output_shown(0, 0).is_some());
        assert!(feed.output_shown(0, 1).is_none());
        assert_eq!(feed.outputs[0].saved.workspace, Some(home));
        feed.show(1);
        assert!(feed.settings.workspace_sync.contains("memory"));
        let ops = feed.carry_out(&Op::TrashWorkspace(1), 5).unwrap();
        assert!(feed.trash(5).is_empty());
        assert!(feed.carry_out(&Op::RestoreWorkspace(1), 6).is_none());
        journal.push(3, 3, &Batch { group: 2, ops }).1.unwrap();
        journal.sync_now(&|| 4).unwrap();
        let actual = recover(journal.storage()).unwrap();
        assert!(actual.notices.is_empty());
        assert_eq!(journal.scene(), &actual.scene);
        assert_eq!(actual.scene.workspaces.len(), 1);
    }
}
