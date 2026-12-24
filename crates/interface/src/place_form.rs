//! Native numeric forms for place authoring. Each operation returns the accepted
//! fields and its evidence together; a failed edit only changes the status line.
use lince_content::{reactive::RtExt, vocab::ItemId, world::World};
use lince_controls::look;
use lince_scene::{Pid, Text, Value};
use std::{cell::RefCell, rc::Rc, sync::Arc};

/// A file path typed into a form: trimmed, and a leading `~` is the home folder (`~/places/a.glb`).
pub(crate) fn path(text: &str) -> std::path::PathBuf {
    let text = text.trim();
    let rest = match text.strip_prefix('~') {
        Some(rest) if rest.is_empty() || rest.starts_with('/') => rest.trim_start_matches('/'),
        _ => return std::path::PathBuf::from(text),
    };
    match std::env::var_os("HOME") {
        Some(home) => std::path::Path::new(&home).join(rest),
        None => std::path::PathBuf::from(text),
    }
}

pub(crate) struct Form {
    pub fields: &'static [(&'static str, &'static str)],
    pub actions: &'static [&'static str],
    pub apply: fn(&str, &[String]) -> Result<(Vec<String>, String), String>,
}

pub(crate) type Accepted = Rc<RefCell<(Vec<String>, String)>>;
type Bind = fn(
    &mut World,
    lince_content::rows::NodeIdx,
    Rc<Vec<lince_content::rows::NodeIdx>>,
    Accepted,
    lince_content::reactive::Signal<Arc<str>>,
);

pub(crate) fn open(
    w: &mut World,
    item: ItemId,
    pid: Pid,
    title: &str,
    settings: &[(Text, Value)],
    form: &'static Form,
    bind: Option<Bind>,
) {
    let saved = |key: &str| {
        settings.iter().find_map(|(k, v)| match v {
            Value::Text(t) if &**k == key => Some(t.to_string()),
            _ => None,
        })
    };
    let input = form
        .fields
        .iter()
        .map(|(name, initial)| saved(name).unwrap_or_else(|| initial.to_string()))
        .collect::<Vec<_>>();
    let accepted = Rc::new(RefCell::new((
        input,
        saved("place.report").unwrap_or_default(),
    )));
    let read = accepted.clone();
    crate::saving::watch(
        w,
        item,
        pid,
        settings,
        Rc::new(move |_, _| {
            let data = read.borrow();
            let mut pairs = form
                .fields
                .iter()
                .zip(&data.0)
                .map(|((key, _), v)| (Text::from(*key), Value::Text(Text::from(v.as_str()))))
                .collect::<Vec<_>>();
            pairs.push((
                Text::from("place.report"),
                Value::Text(Text::from(data.1.as_str())),
            ));
            pairs
        }),
    );
    let caption = title.to_string();
    w.add_item(
        item,
        title,
        Rc::new(move |w, _, root| {
            let frame = look::castle_frame(w, root, &caption);
            let body = look::form_body(w, frame);
            let data = accepted.borrow();
            let fields: Rc<Vec<_>> = Rc::new(
                form.fields
                    .iter()
                    .zip(&data.0)
                    .map(|((key, sample), v)| {
                        look::sized_field(
                            w,
                            body,
                            key,
                            v,
                            8192,
                            look::FieldWidth::for_sample(sample),
                        )
                    })
                    .collect(),
            );
            let status = w.signal(Arc::<str>::from(data.1.as_str()));
            drop(data);
            let kept = accepted.clone();
            let readback = move |w: &mut World, body| {
                look::report(w, body, "Place result", move |w| w.get(status));
                look::report(w, body, "Last accepted place result", move |w| {
                    let current = w.get(status);
                    let data = kept.borrow();
                    if data.1.is_empty() || data.1 == current.as_ref() {
                        "".into()
                    } else {
                        format!("Last accepted result\n{}", data.1).into()
                    }
                });
            };
            if let Some(setup) = bind {
                setup(w, body, fields, accepted.clone(), status);
                readback(w, body);
                return;
            }
            let row = look::wrap_row(w, body);
            for &action in form.actions {
                let data = accepted.clone();
                let fields = fields.clone();
                look::button(w, row, action, move |w| {
                    let values = fields
                        .iter()
                        .map(|&f| look::field_text(w, f))
                        .collect::<Vec<_>>();
                    match (form.apply)(action, &values) {
                        Ok((next, report)) if next.len() == fields.len() => {
                            for (&field, new_value) in fields.iter().zip(&next) {
                                // Preview and Cancel can return identical fields.
                                // Replacing the same text also clears its undo history.
                                if w.field_text(field) != Some(new_value.as_str()) {
                                    w.set_field_text(field, new_value);
                                }
                            }
                            *data.borrow_mut() = (next, report.clone());
                            w.set(status, Arc::from(report));
                        }
                        Ok(_) => {
                            w.set(
                                status,
                                Arc::from("Invalid field count returned by the operation."),
                            );
                        }
                        Err(reason) => {
                            w.set(status, Arc::from(reason));
                        }
                    }
                });
            }
            readback(w, body);
        }),
    );
}

macro_rules! declare_form {
    ($key:literal,$title:literal,$description:literal) => {
        crate::place_form::declare_form!($key, $title, $description, None);
    };
    ($key:literal,$title:literal,$description:literal,$bind:expr) => {
        pub(crate) const ENTRY: crate::store::Entry = crate::store::Entry {
            kind: concat!("place.", $key),
            name: $title,
            description: $description,
            size: [680., 600.],
            group: lince_workspace::model::StoreGroup::Castles,
        };
        pub(crate) const COMPONENTS: crate::store::ComponentKinds = crate::store::ComponentKinds {
            is_kind: |k| k == ENTRY.kind,
            is_default: |_| false,
            seeded: concat!("seeded.place.", $key),
            starting: |_| vec![],
            seed_ops: |_, _| vec![],
            forget: |_, _| {},
            declare: |w, item, kind, title, settings, pid, _| {
                if kind != ENTRY.kind {
                    return false;
                }
                crate::place_form::open(w, item, pid, title, settings, &FORM, $bind);
                true
            },
        };
    };
}
pub(crate) use declare_form;
