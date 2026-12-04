//! Editable context roots. The trusted Program resolves a chosen folder only when
//! sending the configuration to the owning agent. Its capability stays out of labels.
use super::*;
use lince_content::{
    vocab::{FileMode, FileScope},
    world::ShellEvent,
};

pub(super) fn is_field(key: &str) -> bool {
    matches!(key, "session.directories" | "agent.additional_directories")
}

pub(super) fn paths(p: &Panel, w: &World, key: &str) -> Vec<String> {
    let grants = p.directory_grants.borrow();
    p.value(w, key)
        .lines()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|line| match grants.get(&(key.into(), line.into())) {
            Some(grant) => format!("{line} [{grant}]"),
            None => line.to_owned(),
        })
        .collect()
}

pub(super) fn show(p: &Rc<Panel>, w: &mut World, body: NodeIdx, key: &'static str, value: &Value) {
    let initial = array(value)
        .iter()
        .filter_map(Value::as_str)
        .collect::<Vec<_>>()
        .join("\n");
    p.input(
        w,
        body,
        key,
        "Additional directories · agent machine",
        &initial,
        false,
        32768,
    );
    caption(
        w,
        body,
        "One full path per line. Delete a line to remove that context root.",
    );
    p.button(w, body, "Browse and add directory", move |p, w| {
        if p.directory_pick.borrow().is_some() || p.entry.pick.get().is_some() {
            return;
        }
        let (record, thread) = p.target();
        p.directory_pick.replace(Some((record, thread, key.into())));
        w.pick_file(p.item, FileMode::Read, FileScope::Folder, false);
    });
}

pub(super) fn listen(p: &Rc<Panel>, w: &mut World) {
    let p = p.clone();
    w.on_shell(Rc::new(move |w, event| match event {
        ShellEvent::FileGranted { item, grants } if *item == p.item => {
            let Some((record, thread, key)) = p.directory_pick.take() else {
                return;
            };
            if p.target() != (record, thread) {
                return;
            }
            let Some(grant) = grants.first() else { return };
            let source = grant.source.to_string();
            let name = grant.name.replace(['\r', '\n'], " ");
            let mut labels = p.directory_grants.borrow_mut();
            let mut line = format!("{name} (chosen folder)");
            let mut n = 1;
            while labels
                .get(&(key.clone(), line.clone()))
                .is_some_and(|old| *old != source)
            {
                n += 1;
                line = format!("{name} (chosen folder {n})");
            }
            labels.insert((key.clone(), line.clone()), source);
            drop(labels);
            let current = p.value(w, &key);
            if current.lines().any(|existing| existing.trim() == line) {
                return;
            }
            let value = if current.trim_end().is_empty() {
                line
            } else {
                format!("{}\n{line}", current.trim_end())
            };
            if let Some(edit) = p.drafts.borrow_mut().get_mut(&key) {
                if let Some(field) = edit.live {
                    w.set_field_text(field, &value);
                }
                edit.text = value;
            }
        }
        ShellEvent::FileRefused { item, reason }
            if *item == p.item && p.directory_pick.take().is_some() =>
        {
            w.set(p.status, reason.to_string().into());
        }
        _ => {}
    }));
}
