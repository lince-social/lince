//! Which rule matches the selected application: for each selected program window, the rule the
//! order decides on now and what it asks for, kept current while the section shows — asked again
//! whenever the selection changes — with what can be done from there: a new rule for the
//! application, the matching rule's Record, and applying the rules again to the windows.

use super::editor;
use super::model::{Ask, Matched};
use crate::model::{Change, Section};
use crate::state::Shared;
use lince_content::reactive::RtExt;
use lince_content::rows::NodeIdx;
use lince_content::world::{ShellEvent, World};
use lince_controls::look::{self, BODY, INK};
use std::rc::Rc;
use std::sync::Arc;

/// What is said of one window, a line each: the window, the rule, what it asks, a warning.
pub fn lines(m: &Matched) -> Vec<String> {
    let application = if m.app_id.is_empty() {
        "no application ID".to_string()
    } else {
        format!("application {}", m.app_id)
    };
    let rule = match &m.rule {
        Some((uid, title, revision)) => {
            format!("{}: rule {title} · {uid} · revision {revision}", m.name)
        }
        None => format!(
            "{}: no matching application rule; normal or retained preferences are used.",
            m.name
        ),
    };
    let mut lines = vec![format!("{} · {application}", m.name), rule];
    if m.rule.is_some() {
        lines.push(format!("{}: requested {}", m.name, m.requested.summary()));
    }
    if let Some(warning) = &m.warning {
        lines.push(format!("{}: {warning}", m.name));
    }
    lines
}

/// Every line shown, tracked.
fn shown(w: &mut World, sh: &Shared) -> Vec<Arc<str>> {
    w.with(sh.opening.matched, |matched| match matched {
        None => vec![Arc::from(
            "The opening decision of a program window is not available here yet.",
        )],
        Some(windows) if windows.is_empty() => vec![Arc::from(
            "Select a program window to see which rule matches its application.",
        )],
        Some(windows) => windows
            .iter()
            .flat_map(lines)
            .map(|line| Arc::<str>::from(line))
            .collect(),
    })
}

/// The block under `parent`.
pub fn block(w: &mut World, parent: NodeIdx, sh: &Rc<Shared>) -> NodeIdx {
    let col = look::column(w, parent, 4.0);
    look::label(w, col, BODY, INK, "Selected application");
    sh.send(w, Change::Opening(Ask::Probe));
    let ask = sh.clone();
    w.on_shell(Rc::new(move |w: &mut World, ev: &ShellEvent| {
        if matches!(ev, ShellEvent::Selection { .. }) {
            ask.send(w, Change::Opening(Ask::Probe));
        }
    }));
    let list = look::column(w, col, 2.0);
    let s = sh.clone();
    look::keyed(
        w,
        list,
        move |w| shown(w, &s),
        |w, p, line: &Arc<str>| look::paragraph(w, p, look::BODY, INK, line),
    );

    let actions = look::wrap_row(w, col);
    let s = sh.clone();
    look::button(
        w,
        actions,
        "Create a rule from this application",
        move |w| {
            let first = w
                .peek(s.opening.matched)
                .flatten()
                .and_then(|windows| windows.into_iter().next());
            match first {
                Some(m) => editor::open_new(w, &s, Some(&*m.app_id)),
                None => s.say(
                    w,
                    Section::Opening,
                    "Select a program window first: the new rule starts from its application ID.",
                ),
            }
        },
    );
    let s = sh.clone();
    look::button(w, actions, "Open the matching rule Record", move |w| {
        let rule = w
            .peek(s.opening.matched)
            .flatten()
            .and_then(|windows| windows.into_iter().find_map(|m| m.rule));
        match rule {
            Some((uid, _, _)) => s.send(w, Change::Opening(Ask::OpenRecord(uid))),
            None => s.say(
                w,
                Section::Opening,
                "No opening rule matches the selected application.",
            ),
        }
    });
    let s = sh.clone();
    look::button(
        w,
        actions,
        "Reapply opening rules to the selected windows",
        move |w| s.send(w, Change::Opening(Ask::Reapply)),
    );
    col
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::opening::model::{Dimension, Preferences};

    #[test]
    fn a_window_reads_as_its_rule_and_what_it_asks() {
        let requested = Preferences {
            width: Some(Dimension::Pixels(1200)),
            ..Preferences::default()
        };
        let matched = Matched {
            name: Arc::from("Notes"),
            app_id: Arc::from("org.editor"),
            rule: Some((Arc::from("r_a"), Arc::from("Editors"), 3)),
            requested,
            warning: None,
        };
        assert_eq!(
            lines(&matched),
            vec![
                "Notes · application org.editor",
                "Notes: rule Editors · r_a · revision 3",
                "Notes: requested width 1200px"
            ]
        );
        let none = Matched {
            name: Arc::from("Shell"),
            app_id: Arc::from(""),
            rule: None,
            requested: Preferences::default(),
            warning: Some(Arc::from(
                "Opening rule Old is unavailable: it does not read",
            )),
        };
        assert_eq!(
            lines(&none),
            vec![
                "Shell · no application ID",
                "Shell: no matching application rule; normal or retained preferences are used.",
                "Shell: Opening rule Old is unavailable: it does not read"
            ]
        );
    }
}
