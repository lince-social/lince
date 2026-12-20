//! A drawing belongs to the component being edited in one project. Only
//! explicitly applying a checked graph changes that component's link.
mod controls;
mod diagram;
mod keep;
mod response;

use super::super::Library;
use super::{Authored, link};
use crate::driver::ailuros_project::{
    Castle, Shared,
    studies::records::{self, fields, string, values},
};
use lince_ailuros_project::session::sha256_hex;
use lince_content::{reactive::RtExt, rows::NodeIdx, world::World};
use lince_controls::look;
use lince_ecad::kicad::component::ComponentDraft;
use lince_mixed_signal::behavior::{
    self as model, Definition,
    compose::{Draft, Edit, Term},
};
use std::{rc::Rc, sync::Arc};

pub(crate) use controls::show;
pub(crate) use keep::{granted, save_controls};

#[derive(Default)]
pub(crate) struct Editor {
    graph: Option<Draft>,
    undo: Vec<Draft>,
    redo: Vec<Draft>,
    /// Digest of the exact drawing that was explicitly linked.
    linked: Option<String>,
    selection: Vec<String>,
    inspected: bool,
    share: Option<keep::Permission>,
    response: Option<response::Plot>,
    request: u64,
}

impl Editor {
    fn graph(&self) -> Result<&Draft, String> {
        self.graph
            .as_ref()
            .ok_or_else(|| "Start a model or edit the selected behavior first.".into())
    }
    fn id(&self) -> Result<(String, String), String> {
        let d = self.graph()?.definition()?;
        Ok((d.id, d.revision))
    }
    fn current(&self) -> Result<String, String> {
        Ok(sha256_hex(&self.graph()?.bytes()?))
    }
    pub(crate) fn pending(&self) -> bool {
        self.graph.is_some()
            && (self.linked.is_none() || self.linked.as_ref() != self.current().ok().as_ref())
    }
    fn invalidate(&mut self) {
        self.selection.clear();
        self.share = None;
        self.response = None;
        self.request = self.request.wrapping_add(1);
    }
    fn replace(&mut self, draft: Draft) {
        self.invalidate();
        if let Some(old) = self.graph.replace(draft) {
            if self.undo.len() >= 32 {
                self.undo.remove(0);
            }
            self.undo.push(old);
        }
        self.redo.clear();
    }
    fn edit(&mut self, edit: Edit) -> Result<String, String> {
        let next = self.graph()?.apply(edit)?;
        let d = next.definition()?;
        self.replace(next);
        Ok(format!(
            "{} · {} elements · {} terminal(s) · {} internal node(s)",
            d.id,
            d.elements.len(),
            d.ports.len(),
            d.private().len()
        ))
    }
    fn history(&mut self, reverse: bool) -> Result<String, String> {
        let (from, to) = if reverse {
            (&mut self.redo, &mut self.undo)
        } else {
            (&mut self.undo, &mut self.redo)
        };
        let next = from.pop().ok_or("No earlier drawing in this direction.")?;
        if let Some(old) = self.graph.replace(next) {
            to.push(old);
        }
        self.invalidate();
        Ok("Drawing restored. Review the connections before using the model.".into())
    }
    fn select_node(&mut self, name: &str) -> Result<String, String> {
        let d = self.graph()?.definition()?;
        if !d.ports.iter().chain(d.private()).any(|n| n == name) {
            return Err("The node changed. Choose a current node.".into());
        }
        if self.selection.len() >= 2 {
            self.selection.clear();
        }
        if self.selection.iter().any(|n| n == name) {
            self.selection.clear();
            return Ok("Terminal selection cleared.".into());
        }
        self.selection.push(name.into());
        Ok(format!("Selected {}", self.selection.join(" → ")))
    }
    fn checked(&self) -> Result<Authored, String> {
        let draft = self.graph()?;
        let (id, rev) = self.id()?;
        draft.revision(&id, &rev)?;
        let mut model = super::read_back(&id, draft.document())?;
        model.file = format!("experiments/{id}-r{rev}.json");
        Ok(model)
    }
}

fn component(lib: &Library) -> Result<ComponentDraft, String> {
    lib.component
        .borrow()
        .clone()
        .ok_or_else(|| "Open a component in the library first.".into())
}
fn attach(lib: &Library, map: &str) -> Result<String, String> {
    let mut d = component(lib)?;
    let mut editor = lib.composer.borrow_mut();
    let authored = editor.checked()?;
    let selected = link(&authored, &d, map)?;
    super::initial_value(&mut d, &authored);
    d.link_model(Some(selected));
    d.check_draft()?;
    let message = format!(
        "Linked {} · {} · publish to make the revision available.",
        authored.file,
        super::describe(&authored)
    );
    editor.linked = Some(editor.current()?);
    lib.model.replace(Some(authored));
    lib.component.replace(Some(d));
    lib.refused.take();
    lib.previewed.take();
    Ok(message)
}
fn action(
    w: &mut World,
    row: NodeIdx,
    view: &Rc<Castle>,
    title: &str,
    f: impl Fn(&mut World, &Rc<Castle>, &Rc<Shared>) -> Result<String, String> + 'static,
) -> NodeIdx {
    let v = view.clone();
    look::button(w, row, title, move |w| {
        let Some(s) = v.shared(w) else {
            return v.say(w, "Open or start a project first.");
        };
        match f(w, &v, &s) {
            Ok(message) => {
                s.changed(w);
                if !message.is_empty() {
                    v.say(w, message);
                }
            }
            Err(why) => v.say(w, why),
        }
    })
}
fn show_value(
    w: &mut World,
    parent: NodeIdx,
    view: &Rc<Castle>,
    label: &str,
    f: impl Fn(&Editor) -> Result<String, String> + 'static,
) {
    let v = view.clone();
    look::status(w, parent, label, move |w| {
        let Some(s) = v.shared(w) else {
            return Arc::from("No component selected");
        };
        let _ = w.get(s.turn);
        Arc::from(f(&s.work.library.composer.borrow()).unwrap_or_else(|e| e))
    });
}
fn number(raw: &str, what: &str) -> Result<f64, String> {
    raw.trim()
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite())
        .ok_or_else(|| format!("{what} needs a finite SI value."))
}
fn flag(raw: &str) -> Result<bool, String> {
    match raw.trim() {
        "true" | "on" | "1" => Ok(true),
        "false" | "off" | "0" => Ok(false),
        _ => Err("Choose true or false.".into()),
    }
}
fn pairs(raw: &str) -> Result<Vec<[f64; 2]>, String> {
    if raw.len() > 32768 {
        return Err("Use at most 32 KiB of samples.".into());
    }
    raw.split([';', '\n'])
        .filter(|s| !s.trim().is_empty())
        .map(|record| {
            let (x, y) = record
                .split_once(',')
                .ok_or("Write pairs as x,y separated by semicolons.")?;
            Ok([number(x, "Stimulus")?, number(y, "Response")?])
        })
        .collect()
}

/// The link on the current variant, including the independent map, must still
/// name the bytes the builder saw when choosing this model.
fn same_link(d: &ComponentDraft, model: &Authored) -> Result<(), String> {
    let selected = d
        .model
        .as_ref()
        .ok_or("Apply the model to this component first.")?;
    if link(model, d, &selected.map_text())? != *selected {
        return Err(
            "The component, its terminals or the selected model changed. Link it again.".into(),
        );
    }
    Ok(())
}

pub(crate) fn publishable(lib: &Library, model: &Authored) -> Result<(), String> {
    if lib.composer.borrow().pending() {
        return Err("Use the checked graph on this component before publishing.".into());
    }
    let draft = component(lib)?;
    draft.check_draft()?;
    same_link(&draft, model)
}
