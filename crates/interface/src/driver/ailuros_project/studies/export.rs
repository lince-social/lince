//! Freeze one result when the builder asks to export. A folder grant
//! applies to this view and attachment, and each member is create-only.
use super::super::{Ask, Castle, pick};
use lince_content::{bus::SaveOutcome, reactive::RtExt, world::World};
use std::{rc::Rc, sync::Arc};

pub(crate) struct Transfer {
    attachment: u64,
    files: Vec<(String, Arc<[u8]>)>,
}

pub(crate) fn request(
    w: &mut World,
    view: &Rc<Castle>,
    id: &str,
    files: Vec<(&'static str, String)>,
) {
    if super::name(id).is_err()
        || files.is_empty()
        || files.iter().any(|(extension, _)| {
            extension.is_empty()
                || !extension
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'.' || c == b'-')
        })
    {
        return view.say(w, "Choose a valid study name and file format.");
    }
    let files = files
        .into_iter()
        .map(|(suffix, contents)| (format!("{id}.{suffix}"), Arc::from(contents.into_bytes())))
        .collect();
    view.study_export.replace(Some(Transfer {
        attachment: w.get(view.attached),
        files,
    }));
    pick(w, view.item, Ask::StudyFolder);
}
pub(crate) fn granted(w: &mut World, view: &Rc<Castle>, source: &str, name: &str) {
    let Some(request) = view.study_export.take() else {
        return view.say(w, "Choose the study to export again.");
    };
    next(
        w,
        view.clone(),
        Rc::new(request),
        source.into(),
        name.into(),
        0,
    );
}
fn next(
    w: &mut World,
    view: Rc<Castle>,
    request: Rc<Transfer>,
    folder: String,
    name: String,
    i: usize,
) {
    if view.gone.get() || w.get(view.attached) != request.attachment {
        return view.say(
            w,
            format!("Export stopped after {i} files because the project changed."),
        );
    }
    let Some((file, bytes)) = request.files.get(i) else {
        return view.say(w, format!("Exported {i} files to {name}."));
    };
    let file = file.clone();
    let id = w.save_file(&format!("{folder}/{file}"), bytes.clone(), None);
    w.on_saved(id, move |w, result| match result {
        SaveOutcome::Accepted { .. } => next(w, view, request, folder, name, i + 1),
        SaveOutcome::Changed(e) | SaveOutcome::Failed(e) | SaveOutcome::Refused(e) => {
            view.say(w, format!("Export stopped at {file} after {i} files · {e}"))
        }
    });
}
