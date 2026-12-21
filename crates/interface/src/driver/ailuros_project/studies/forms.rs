//! A named variant is an ordinary project edit. Changing the name offers
//! another design without overwriting the first. A job runs only a saved
//! configuration, with the result inspector tied to that exact configuration.
use super::super::{Castle, Shared, apply_edit, caption, group};
use super::{
    Field, Key,
    jobs::{self, Job},
};
use lince_ailuros_project::session::Session;
use lince_content::{
    reactive::RtExt,
    rows::NodeIdx,
    style::{LayoutStyle, Sizing},
    world::World,
};
use lince_controls::look;
use serde::{Serialize, de::DeserializeOwned};
use std::{rc::Rc, sync::Arc};

pub(crate) trait Study<const N: usize>: 'static {
    type Config: Serialize + DeserializeOwned + PartialEq;
    type Output: DeserializeOwned;
    const KIND: &'static str;
    const TITLE: &'static str;
    const BUDGET_MS: u64 = 2000;
    fn parse(&self, shared: &Shared, entry: [String; N]) -> Result<Self::Config, String>;
    fn fields(&self, c: &Self::Config) -> [String; N];
    fn destination(&self, _s: &Session, _key: &Key, _c: &Self::Config) -> Result<(), String> {
        Ok(())
    }
    fn prepare(&self, s: &Session, key: Key, c: Self::Config) -> Result<Job, String>;
    fn inspect(
        &self,
        s: &Session,
        c: &Self::Config,
        field: &Field<Self::Output>,
        query: &str,
    ) -> Result<String, String>;
}

pub(crate) fn input(
    w: &mut World,
    row: NodeIdx,
    label: &str,
    initial: &str,
    width: f32,
) -> NodeIdx {
    let column = look::column(w, row, 2.);
    caption(w, column, label);
    look::input(
        w,
        column,
        LayoutStyle::default().w(Sizing::Fixed(width)),
        label,
        initial,
        4096,
    )
}

pub(crate) fn text(w: &mut World, id: NodeIdx) -> String {
    w.field_value(id)
        .map(|(s, _)| s.to_string())
        .unwrap_or_default()
}

#[derive(Clone, Copy)]
pub(crate) struct Form<const N: usize> {
    pub section: NodeIdx,
    pub id: NodeIdx,
    pub entries: [NodeIdx; N],
    pub query: NodeIdx,
}

pub(crate) fn panel<const N: usize, T: Study<N>>(
    w: &mut World,
    body: NodeIdx,
    view: &Rc<Castle>,
    study: T,
    help: &[&str],
    fields: [(&str, &str, f32); N],
    query: &str,
) -> Form<N> {
    panel_with_selection(w, body, view, study, help, fields, query, |_, _, q| Ok(q))
}

/// A query with several matches can be refined further in the same panel.
/// Resolve that choice against the current result before inspecting it.
pub(crate) fn panel_with_selection<const N: usize, T: Study<N>>(
    w: &mut World,
    body: NodeIdx,
    view: &Rc<Castle>,
    study: T,
    help: &[&str],
    fields: [(&str, &str, f32); N],
    query: &str,
    selection: impl Fn(&mut World, &Field<T::Output>, String) -> Result<String, String> + 'static,
) -> Form<N> {
    let title = T::TITLE;
    let section = group(w, body, title);
    for note in help {
        caption(w, section, note);
    }
    let row = look::wrap_row(w, section);
    let id = input(w, row, &format!("{title} name"), "first", 110.);
    let entries = fields.map(|(name, value, width)| input(w, row, name, value, width));
    let row = look::wrap_row(w, section);
    let study = Rc::new(study);
    for action in ["Save", "Load", "Run"] {
        let (v, spec) = (view.clone(), study.clone());
        look::button(w, row, &format!("{action} {title}"), move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open a project first.");
            };
            let key = match Key::new(T::KIND, look::field_text(w, id).trim()) {
                Ok(k) => k,
                Err(e) => return v.say(w, e),
            };
            if action == "Load" {
                let read = key.read::<T::Config>(&shared.session.borrow());
                match read {
                    Ok(c) => {
                        for (field, value) in entries.into_iter().zip(spec.fields(&c)) {
                            w.set_field_text(field, &value);
                        }
                        v.say(w, format!("Loaded {title} · {}", key.id));
                    }
                    Err(e) => v.say(w, e),
                }
                return;
            }
            let config = match spec.parse(
                &shared,
                entries.map(|f| look::field_text(w, f).trim().to_string()),
            ) {
                Ok(c) => c,
                Err(e) => return v.say(w, format!("{title} refused · {e}")),
            };
            let target = spec.destination(&shared.session.borrow(), &key, &config);
            if let Err(e) = target {
                return v.say(w, e);
            }
            if action == "Save" {
                match key.edit(&config) {
                    Ok(edit) => apply_edit(w, &v, &shared, title, edit),
                    Err(e) => v.say(w, e),
                }
                return;
            }
            let job = {
                let session = shared.session.borrow();
                key.read::<T::Config>(&session).and_then(|saved| {
                    if saved != config {
                        return Err(format!(
                            "Inputs changed. Save or reload {title} before running."
                        ));
                    }
                    spec.prepare(&session, key.clone(), saved)
                })
            };
            match job {
                Ok(job) => jobs::submit_study(w, &v, &shared, title, T::BUDGET_MS, key, job),
                Err(e) => v.say(w, format!("{title} refused · {e}")),
            }
        });
    }
    let query = input(w, row, &format!("{title} inspect"), query, 180.);
    let v = view.clone();
    let prefix = format!("experiments/{}.", T::KIND);
    look::status(w, section, &format!("{title} variants"), move |w| {
        let Some(shared) = v.shared(w) else {
            return Arc::from("No project opened.");
        };
        let _ = w.get(shared.turn);
        let session = shared.session.borrow();
        let names = session
            .sources()
            .keys()
            .filter_map(|k| k.strip_prefix(&prefix)?.strip_suffix(".study.json"))
            .collect::<Vec<_>>();
        if names.is_empty() {
            Arc::from("Choose a name and save the inputs.")
        } else {
            Arc::from(format!(
                "Saved · {} · change name to save another variant",
                names.join(", ")
            ))
        }
    });
    let v = view.clone();
    look::status(w, section, &format!("{title} result"), move |w| {
        let Some(shared) = v.shared(w) else {
            return Arc::from("No project opened.");
        };
        let _ = w.get(shared.turn);
        let id = text(w, id);
        let query = text(w, query);
        let s = shared.session.borrow();
        let read = || -> Result<String, String> {
            let key = Key::new(T::KIND, id.trim())?;
            if s.bytes_of(&key.path()).is_none() {
                return Ok("No saved configuration under this name.".into());
            }
            let c = key.read::<T::Config>(&s)?;
            let result = key.result::<T::Output>(&s)?;
            let selected = selection(w, &result, query)?;
            let text = study.inspect(&s, &c, &result, selected.trim())?;
            Ok(format!("Saved {} · {} · {text}", key.id, result.producer))
        };
        Arc::from(read().unwrap_or_else(|e| e))
    });
    Form {
        section,
        id,
        entries,
        query,
    }
}

pub(crate) fn number(v: &str) -> Result<f64, String> {
    v.trim()
        .parse::<f64>()
        .ok()
        .filter(|n| n.is_finite())
        .ok_or_else(|| format!("Expected a finite number, found {v:?}"))
}
pub(crate) fn vector<const N: usize>(text: &str) -> Result<[f64; N], String> {
    text.split(',')
        .map(number)
        .collect::<Result<Vec<_>, _>>()?
        .try_into()
        .map_err(|_| format!("Give {N} numbers separated by commas"))
}
pub(crate) fn list<const N: usize>(v: [f64; N]) -> String {
    v.map(|x| x.to_string()).join(",")
}
pub(crate) fn positive(v: &str) -> Result<f64, String> {
    let n = number(v)?;
    if n <= 0. {
        return Err(format!("Expected a positive number, found {v:?}"));
    }
    Ok(n)
}
