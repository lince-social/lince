//! Earlier output stays in its own archive. Changing a desired producer is
//! a project edit, separate from discovering which tools happen to be installed.
use super::{Session, records};
use crate::driver::ailuros_project::{Castle, apply_edit, caption};
use lince_ailuros_package::Role;
use lince_content::{rows::NodeIdx, world::World};
use lince_controls::look;
use std::{collections::BTreeSet, rc::Rc};

fn describe(s: &Session, page: usize) -> Result<String, String> {
    let choices = s.selected_producers()?;
    let prior = s.earlier_derivations();
    let stale = s.stale_derivations();
    let all = s
        .sources()
        .iter()
        .filter(|(_, m)| m.role == Role::Derived)
        .map(|(p, _)| p)
        .chain(prior.keys())
        .chain(choices.keys())
        .collect::<BTreeSet<_>>();
    let pages = all.len().div_ceil(10).max(1);
    if page == 0 || page > pages {
        return Err(format!(
            "Choose a generated file page between 1 and {pages}."
        ));
    }
    let mut lines = vec![format!(
        "{} generated paths · {} stale · page {page} of {pages}",
        all.len(),
        stale.len()
    )];
    for path in all.into_iter().skip((page - 1) * 10).take(10) {
        let mut line = path.clone();
        if let Some(m) = s.sources().get(path).filter(|m| m.role == Role::Derived) {
            let state = if let Some(why) = stale.get(path) {
                format!("stale · excluded from next save · {why}")
            } else {
                "current inputs".to_string()
            };
            line.push_str(&format!(
                " · {state} · {} · SHA-256 {}\nUses {}",
                m.producer.as_deref().unwrap_or("unknown producer"),
                m.digest,
                m.inputs.join(", ")
            ));
        }
        if let Some(tool) = choices.get(path) {
            line.push_str(&format!(" · selected {tool}"));
        }
        if let Some(revision) = prior.get(path) {
            line.push_str(&format!(
                " · historical result in {revision} · use Export revision"
            ));
        }
        lines.push(line);
    }
    Ok(lines.join("\n"))
}
pub(crate) fn controls(w: &mut World, parent: NodeIdx, v: &Rc<Castle>) {
    records::section(w, parent, v, "Generated file history", |w, parent, v| {
        caption(
            w,
            parent,
            "To require a different tool version, select its generated path and give the exact producer. Existing outputs stay in the earlier revision. Clearing a choice restores the producer recorded with the file.",
        );
        let [page, path, tool] = records::fields(
            w,
            parent,
            [
                ("Generated file page", "1", 70.),
                ("Generated path", "", 280.),
                ("Required producer and version", "", 245.),
            ],
        );
        records::show(w, parent, v, "Result provenance", move |w, s| {
            describe(
                s,
                records::string(w, page)
                    .parse()
                    .map_err(|_| "Enter a positive page number.")?,
            )
        });
        let row = look::wrap_row(w, parent);
        for (title, select) in [("Choose producer", true), ("Clear producer choice", false)] {
            let v = v.clone();
            look::button(w, row, title, move |w| {
                let Some(shared) = v.shared(w) else {
                    return v.say(w, "Open a project first.");
                };
                let (path, tool) = (records::string(w, path), records::string(w, tool));
                let edit = shared
                    .session
                    .borrow()
                    .choose_producer(&path, select.then_some(tool.as_str()));
                match edit {
                    Ok(e) => apply_edit(w, &v, &shared, title, e),
                    Err(e) => v.say(w, e),
                }
            });
        }
    });
}
