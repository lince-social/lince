//! Native editable Laboratory forms with one accepted document per placed item.
//! Reducers return a complete candidate. A failed preview/edit leaves the saved source intact.
use lince_content::{
    reactive::{RtExt, Signal},
    rows::NodeIdx,
    vocab::ItemId,
    world::World,
};
use lince_controls::look;
use lince_scene::{Pid, Text, Value};
use std::{cell::RefCell, rc::Rc, sync::Arc};
pub(crate) struct Form {
    pub initial: &'static str,
    pub fields: &'static [(&'static str, &'static str)],
    pub actions: &'static [&'static str],
    pub describe: fn(&str) -> Result<String, String>,
    pub edit: fn(&str, &str, &[String]) -> Result<(String, String), String>,
    /// The fields' text read back from an accepted document, in field order (`None`, or a field
    /// past the end: its default), so a reopened form shows what was accepted, not the defaults.
    pub fields_of: fn(&str) -> Vec<Option<String>>,
}
/// `fields_of` for a document that is the fields joined by `sep`: each part, when there are as
/// many parts as fields.
pub(crate) fn joined<const N: usize>(doc: &str, sep: char) -> Vec<Option<String>> {
    let parts: Vec<_> = doc.split(sep).map(|p| Some(p.to_owned())).collect();
    if parts.len() == N { parts } else { Vec::new() }
}
#[derive(Clone, Copy)]
pub(crate) struct FileExchange {
    pub read: fn(&str) -> Result<String, String>,
    pub write: fn(&str) -> Result<String, String>,
}
pub(crate) type StudyReport = Rc<RefCell<Option<(String, String)>>>;
pub(crate) trait FormSource {
    fn extra(
        &self,
        _w: &mut World,
        _body: lince_content::rows::NodeIdx,
        _doc: Rc<RefCell<String>>,
        _status: lince_content::reactive::Signal<Arc<str>>,
        _study: StudyReport,
    ) {
    }

    fn parts(&self) -> (&Form, Option<FileExchange>);
}
impl FormSource for Form {
    fn parts(&self) -> (&Form, Option<FileExchange>) {
        (self, None)
    }
}
impl FormSource for (Form, FileExchange) {
    fn parts(&self) -> (&Form, Option<FileExchange>) {
        (&self.0, Some(self.1))
    }
}
fn exchange(
    form: &Form,
    files: FileExchange,
    path: &str,
    opening: bool,
    captured: &str,
) -> Result<(String, String), String> {
    use std::io::{Read, Write};
    if opening {
        let mut text = String::new();
        std::fs::File::open(path)
            .and_then(|f| f.take(4_194_305).read_to_string(&mut text))
            .map_err(|e| e.to_string())?;
        if text.len() > 4_194_304 {
            return Err("exchange exceeds 4 MiB".into());
        }
        let next = (files.read)(&text)?;
        let info = (form.describe)(&next)?;
        Ok((next, info))
    } else {
        let output = (files.write)(captured)?;
        let mut target = std::fs::File::create_new(path).map_err(|e| e.to_string())?;
        if let Err(e) = target
            .write_all(output.as_bytes())
            .and_then(|_| target.sync_all())
        {
            drop(target);
            let _ = std::fs::remove_file(path);
            return Err(e.to_string());
        }
        Ok((captured.to_owned(), format!("Published {path}")))
    }
}

fn file_controls(
    w: &mut World,
    body: NodeIdx,
    form: &'static Form,
    files: FileExchange,
    source: Rc<RefCell<String>>,
    inputs: Rc<Vec<NodeIdx>>,
    feedback: (Signal<Arc<str>>, Signal<Arc<str>>),
) {
    let (report, refusal) = feedback;
    let path_field = look::field(w, body, "Exchange file path", "", 4096);
    let row = look::wrap_row(w, body);
    let pending = w.signal(false);
    let notice = w.signal(Arc::<str>::from(""));
    look::progress(w, body, "File exchange", move |w| (w.get(notice), None));
    for (action, opening) in [("Open file", true), ("Publish new file", false)] {
        let source = source.clone();
        let inputs = inputs.clone();
        look::guarded_button(w, row, action, pending, move |w| {
            let path = look::field_text(w, path_field);
            if path.is_empty() {
                w.set(notice, "Enter an exchange file path.".into());
                return;
            }
            let accepted = source.clone();
            let fields = inputs.clone();
            let prior = accepted.borrow().clone();
            let captured = prior.clone();
            let filename = path.clone();
            // Compare the exact drafts, including whitespace, before a read
            // replaces anything. An edit can land while the worker is busy.
            let drafts: Vec<_> = fields
                .iter()
                .map(|&n| w.field_text(n).unwrap_or_default().to_owned())
                .collect();
            let progress = if opening {
                "Opening file…"
            } else {
                "Publishing accepted document…"
            };
            w.set(pending, true);
            w.set(notice, progress.into());
            let started = w.try_job(
                (),
                move |()| exchange(form, files, &filename, opening, &captured),
                move |w, reply| {
                    if w.peek(pending).is_none() {
                        return;
                    }
                    w.set(pending, false);
                    let changed = *accepted.borrow() != prior;
                    let message = match reply {
                        Err(e) => format!("Exchange failed · {e}"),
                        Ok((_, info)) if !opening => {
                            if changed {
                                format!("{info} · the published version predates your latest edit")
                            } else {
                                info
                            }
                        }
                        Ok(_)
                            if changed
                                || look::field_text(w, path_field) != path
                                || fields
                                    .iter()
                                    .zip(&drafts)
                                    .any(|(&n, draft)| w.field_text(n) != Some(draft.as_str())) =>
                        {
                            "Open skipped because the form changed. Your edits are still here."
                                .into()
                        }
                        Ok((next, info)) => {
                            let values = (form.fields_of)(&next);
                            for (i, &n) in fields.iter().enumerate() {
                                let value = values
                                    .get(i)
                                    .and_then(Option::as_deref)
                                    .unwrap_or(form.fields[i].1);
                                if w.field_text(n) != Some(value) {
                                    w.set_field_text(n, value);
                                }
                            }
                            *accepted.borrow_mut() = next;
                            w.set(refusal, "".into());
                            w.set(report, info.into());
                            format!("Opened {path}")
                        }
                    };
                    w.set(notice, message.into());
                },
            );
            if started.is_err() {
                w.set(pending, false);
                w.set(notice, "File exchange unavailable. Try again.".into());
            }
        });
    }
}

pub(crate) fn open(
    w: &mut World,
    item: ItemId,
    title: &str,
    settings: &[(Text, Value)],
    pid: Pid,
    model: &'static impl FormSource,
) {
    let (form, files) = model.parts();
    const KEY: &str = "document";
    let source = settings
        .iter()
        .find_map(|(k, v)| match v {
            Value::Text(text) if &**k == KEY => Some(text.to_string()),
            _ => None,
        })
        .unwrap_or_else(|| form.initial.to_owned());
    let source = Rc::new(RefCell::new(source));
    let saved = source.clone();
    let study: StudyReport = Rc::new(RefCell::new(settings.iter().find_map(|(key, value)| {
        if key.as_ref() == "linked-study.v1"
            && let Value::Text(text) = value
        {
            serde_json::from_str(text).ok()
        } else {
            None
        }
    })));
    let saved_study = study.clone();
    crate::saving::watch(
        w,
        item,
        pid,
        settings,
        Rc::new(move |_, _| {
            let mut settings = vec![(
                Text::from(KEY),
                Value::Text(Text::from(saved.borrow().as_str())),
            )];
            if let Some((snapshot, result)) = saved_study.borrow().as_ref()
                && snapshot == &*saved.borrow()
                && let Ok(encoded) = serde_json::to_string(&(snapshot, result))
            {
                settings.push((Text::from("linked-study.v1"), Value::Text(encoded.into())));
            }
            settings
        }),
    );
    let title_owned = title.to_owned();
    w.add_item(
        item,
        title,
        Rc::new(move |w, _, root| {
            let frame = look::castle_frame(w, root, &title_owned);
            let body = look::form_body(w, frame);
            let report = w.signal(Arc::<str>::from(
                study
                    .borrow()
                    .as_ref()
                    .filter(|(snapshot, _)| snapshot == &*source.borrow())
                    .map(|(_, result)| result.clone())
                    .unwrap_or_else(|| (form.describe)(&source.borrow()).unwrap_or_else(|e| e)),
            ));
            if !w.is_inert(item) {
                model.extra(w, body, source.clone(), report, study.clone());
                // An accepted document (a reopened placement, or an edit before a rebuild) fills
                // the fields; a fresh form shows its defaults.
                let accepted = source.borrow().clone();
                let restored = if accepted == form.initial {
                    Vec::new()
                } else {
                    (form.fields_of)(&accepted)
                };
                let mut inputs = Vec::new();
                for (i, &(label, initial)) in form.fields.iter().enumerate() {
                    let value = restored
                        .get(i)
                        .and_then(Option::as_deref)
                        .unwrap_or(initial);
                    inputs.push(look::sized_field(
                        w,
                        body,
                        label,
                        value,
                        4096,
                        look::FieldWidth::for_sample(initial),
                    ));
                }
                let inputs = Rc::new(inputs);
                let refusal = w.signal(Arc::<str>::from(""));
                if let Some(files) = files {
                    file_controls(
                        w,
                        body,
                        form,
                        files,
                        source.clone(),
                        inputs.clone(),
                        (report, refusal),
                    );
                }
                let row = look::wrap_row(w, body);
                for &action in form.actions {
                    let source = source.clone();
                    let inputs = inputs.clone();
                    look::button(w, row, action, move |w| {
                        let values = inputs
                            .iter()
                            .map(|&f| look::field_text(w, f))
                            .collect::<Vec<_>>();
                        let candidate = (form.edit)(&source.borrow(), action, &values);
                        match candidate {
                            Ok((next, output)) => {
                                *source.borrow_mut() = next;
                                w.set(refusal, "".into());
                                w.set(report, output.into());
                            }
                            Err(e) => w.set(refusal, format!("Edit refused · {e}").into()),
                        }
                    });
                }
                // Leave the independently accepted document and its report
                // in view when the latest edit is refused.
                w.effect(move |w| {
                    let message = w.get(refusal);
                    if !message.is_empty() {
                        let warning = look::paragraph(w, body, look::BODY, look::DANGER, &message);
                        look::copyable_output(w, warning);
                        if let Some(s) = w.rows.semantics.get_mut(&warning) {
                            s.live = Some(lince_content::rows::Live::Polite);
                            w.sem_dirty.insert(warning);
                        }
                        w.reveal_after_layout(warning);
                    }
                });
            }
            let result = look::column(w, body, look::CASTLE_GAP);
            if !w.is_inert(item) {
                w.copyable_text(result, move |w| {
                    if let Some(value) = w.peek(report) {
                        w.copy_text(&value);
                    }
                });
            }
            w.effect(move |w| {
                let output = w.get(report);
                w.untrack(|w| {
                    for line in output.lines() {
                        let label = look::paragraph(w, result, look::BODY, look::INK, line);
                        if !w.is_inert(item) {
                            w.selectable_block(result, label);
                        }
                    }
                });
            });
        }),
    );
}
