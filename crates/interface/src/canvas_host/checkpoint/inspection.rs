use super::{Definition, Pid, Project, private, read, uid};
use lince_content::{reactive::RtExt, world::World};
use lince_controls::look;
use std::{collections::BTreeMap, io, path::Path, sync::Arc};

struct Report {
    workspace: Pid,
    text: String,
    pages: Vec<usize>,
}

impl Report {
    fn new(workspace: Pid, text: String) -> Self {
        let mut pages = vec![0];
        let mut lines = 0;
        for (offset, c) in text.char_indices() {
            if c == '\n' {
                lines += 1;
            }
            if offset - pages[pages.len() - 1] >= 1800 || lines > 42 {
                pages.push(offset);
                lines = 0;
            }
        }
        pages.push(text.len());
        Self {
            workspace,
            text,
            pages,
        }
    }

    fn page(&self, index: usize) -> &str {
        &self.text[self.pages[index]..self.pages[index + 1]]
    }
}

fn changes(old: &Definition, current: &Definition) -> Vec<String> {
    let mut lines = Vec::new();
    for (label, changed) in [
        ("title", old.name != current.name),
        ("description", old.description != current.description),
        ("slug", old.slug != current.slug),
        (
            "saved views and lighting",
            old.layout.environment != current.layout.environment,
        ),
        (
            "rules and physics",
            old.layout.physics != current.layout.physics
                || old.layout.rules != current.layout.rules,
        ),
        (
            "theme",
            old.layout.themes != current.layout.themes
                || old.layout.theme != current.layout.theme
                || old.layout.tokens != current.layout.tokens,
        ),
        ("tiling", old.layout.tiling != current.layout.tiling),
        (
            "stacking or membership",
            !old.layout.items.iter().map(|item| &item.id).eq(current
                .layout
                .items
                .iter()
                .map(|item| &item.id)),
        ),
    ] {
        if changed {
            lines.push(format!("Changed {label}"));
        }
    }
    let mut items = old
        .layout
        .items
        .iter()
        .map(|i| (&i.id, i))
        .collect::<BTreeMap<_, _>>();
    for item in &current.layout.items {
        let Some(before) = items.remove(&item.id) else {
            lines.push(format!("Added {} ({})", item.id, item.kind));
            continue;
        };
        if before == item {
            continue;
        }
        let mut fields = Vec::new();
        for (name, changed) in [
            ("position", before.center != item.center),
            ("size", before.size != item.size),
            (
                "owner",
                before.kind != item.kind
                    || before.schema != item.schema
                    || before.requires_owner != item.requires_owner,
            ),
            ("settings", before.config != item.config),
            ("state", before.state != item.state),
            ("appearance", before.tokens != item.tokens),
            (
                "bindings",
                before.target != item.target || before.bindings != item.bindings,
            ),
            (
                "parts",
                before.parts != item.parts || before.group != item.group,
            ),
            (
                "presentation",
                before.visibility != item.visibility || before.metadata != item.metadata,
            ),
        ] {
            if changed {
                fields.push(name);
            }
        }
        lines.push(format!("Changed {} · {}", item.id, fields.join(", ")));
    }
    for id in items.keys() {
        lines.push(format!("Removed {id}"));
    }
    lines
}

fn inspect(root: &Path, name: &str, pid: Pid, review: bool) -> io::Result<Report> {
    let canonical = format!("Workspace-{}.lingua", pid.ulid());
    if name != canonical && !Project::renamed(name) {
        return Err(io::Error::other("Invalid workspace filename."));
    }
    let dir = private::root(root)?;
    let source = read(&dir, name)?.ok_or(io::ErrorKind::NotFound)?;
    let expected = uid("r", pid);
    let (project, definition) = Project::read(source, |path| {
        if !path.starts_with(&format!("Part-{}-", pid.ulid())) {
            return Err("Choose a workspace-local part.".into());
        }
        read(&dir, path)
            .map_err(|e| e.to_string())?
            .ok_or_else(|| "Missing workspace part.".into())
    })
    .map_err(io::Error::other)?;
    if definition.uid != expected {
        return Err(io::Error::other("Workspace identity changed."));
    }
    let mut text = format!("{}\n", root.join(name).display());
    if review {
        let accepted = read(
            &private::subdir(&dir, ".accepted")?,
            &format!("{}.base", pid.ulid()),
        )?
        .ok_or_else(|| io::Error::other("Save the workspace before reviewing file changes."))?;
        let (_, old) = Project::baseline(&accepted).map_err(io::Error::other)?;
        let before = old.definition().map_err(io::Error::other)?;
        if before.uid != expected {
            return Err(io::Error::other("The workspace baseline changed."));
        }
        let diff = changes(&before, &definition);
        if diff.is_empty() {
            text.push_str("No field changes since the last accepted file.");
        } else {
            text.push_str("File changes since the last accepted version\n");
            text.push_str(&diff.join("\n"));
            text.push_str(
                "\nFor new behavior, resources or conflicting edits, review a separate copy.",
            );
        }
    } else {
        text.push_str(&project.root);
        for (filename, part) in project.parts {
            text.push_str(&format!("\n{filename}\n"));
            text.push_str(&part);
        }
    }
    Ok(Report::new(pid, text))
}

pub(crate) fn controls(
    w: &mut World,
    parent: lince_sync::Node,
    files: crate::workspace::config::Files,
    settings: lince_content::reactive::Signal<lince_workspace::model::Settings>,
) {
    let item = w.rows.item[parent as usize];
    let pending = w.signal(false);
    let report = w.signal(None::<Arc<Report>>);
    let page = w.signal(0usize);
    let row = look::wrap_row(w, parent);
    let available = move |w: &World| {
        let pid = crate::workspace::active(w)?;
        (!w.gated()
            && w.cell_source(item).is_none()
            && !crate::lesson::temporary_workspace(w, pid)
            && !crate::workspace::temporary::is(w, pid))
        .then_some(pid)
    };
    for (label, review) in [("Open source", false), ("Review changes", true)] {
        let files = files.clone();
        look::button(w, row, label, move |w| {
            let Some(pid) = available(w) else { return };
            if w.peek(pending) != Some(false) {
                return;
            }
            let Some((runtime, _)) = crate::canvas_host::inspector::backend(w) else {
                return;
            };
            let path = std::path::PathBuf::from(files.path(pid).as_ref());
            let poster = w.poster();
            w.set(pending, true);
            w.set_always(report, None);
            runtime.spawn_blocking(move || {
                let result = path
                    .parent()
                    .zip(path.file_name().and_then(|f| f.to_str()))
                    .ok_or(io::ErrorKind::NotFound.into())
                    .and_then(|(root, name)| inspect(root, name, pid, review));
                poster.post(move |w| {
                    if !w.rt.signal_alive(pending.id) {
                        return;
                    }
                    w.set(pending, false);
                    if available(w) != Some(pid) {
                        return;
                    }
                    match result {
                        Ok(text) => {
                            w.set(page, 0);
                            w.set_always(report, Some(Arc::new(text)));
                        }
                        Err(e) => w
                            .notices
                            .push(format!("Cannot inspect this workspace file. {e}").into()),
                    }
                });
            });
        });
    }
    w.effect(move |w| {
        w.with(settings, |_| ());
        let Some(open) = w.get(report) else { return };
        if available(w) != Some(open.workspace) {
            w.set_always(report, None);
            return;
        }
        let at = w.get(page).min(open.pages.len() - 2);
        let row = look::wrap_row(w, parent);
        look::label(
            w,
            row,
            look::SMALL,
            look::MUTED,
            &format!("{} / {}", at + 1, open.pages.len() - 1),
        );
        if at > 0 {
            look::button(w, row, "Previous", move |w| w.set(page, at - 1));
        }
        if at + 2 < open.pages.len() {
            look::button(w, row, "Next", move |w| w.set(page, at + 1));
        }
        look::button(w, row, "Close source", move |w| w.set_always(report, None));
        look::paragraph(w, parent, look::SMALL, look::MUTED, open.page(at));
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_pages_preserve_utf8_and_diff_uses_item_keys() {
        let content = "行 αβγδεζ\n".repeat(900);
        let report = Report::new(Pid::NIL, content.clone());
        let recovered: String = (0..report.pages.len() - 1)
            .map(|i| report.page(i))
            .collect();
        assert_eq!(recovered, content);
        let old = Definition::parse(include_str!(
            "../../../../nucleus/examples/Workspace.lingua"
        ))
        .unwrap();
        let mut edited = old.clone();
        edited.layout.items[1].center[1] += 4.;
        edited.layout.items[1].state.clear();
        edited.layout.items.swap(0, 1);
        assert_eq!(
            changes(&old, &edited),
            [
                "Changed stacking or membership",
                "Changed notes · position, state"
            ]
        );
    }

    #[test]
    fn inspection_reads_the_private_manifest_and_its_parts_without_writing() {
        let dir = tempfile::tempdir().unwrap();
        let mut files = super::super::Files::open(dir.path()).unwrap();
        let pid = Pid::generate();
        let mut definition = Definition::parse(include_str!(
            "../../../../nucleus/examples/Workspace.lingua"
        ))
        .unwrap();
        definition.uid = uid("r", pid);
        files.split.insert(pid);
        files
            .checkpoint(pid, definition, |_, _, _| panic!())
            .unwrap();
        let name = &files.cache[&pid].name;
        let root = dir.path().join("workspaces");
        assert!(
            inspect(&root, name, pid, false)
                .unwrap()
                .text
                .contains("editable-sand")
        );
        assert!(
            inspect(&root, name, pid, true)
                .unwrap()
                .text
                .contains("No field changes")
        );
        assert!(inspect(&root, name, Pid::generate(), true).is_err());
        assert!(inspect(&root, "../private.lingua", pid, false).is_err());
        assert!(!files.changed());
    }
}
