//! Local preview only. The Cell's design owner still performs Capture and
//! the independent durable review. Neither uses this drawing as evidence.
use super::*;
use crate::geist::design::WorkspacePreview;

pub(super) fn controls(w: &mut World, parent: NodeIdx, fields: Fields) {
    let cache = w.signal(None::<Arc<WorkspacePreview>>);
    let visible = w.signal(None::<u64>);
    let busy = w.signal(false);
    let editor = fields.editor;
    let row = look::wrap_row(w, parent);
    look::button(w, row, "Preview saved region", move |w| {
        if w.peek(busy) != Some(false) {
            editor.say(w, "A preview is already being prepared.");
            return;
        }
        let backend = w.ext::<crate::driver::furnish_room::live::Setup>().map(|b| b.0.clone());
        let Some((handle, engine)) = backend.and_then(|b| Some((b.runtime()?, b.engine()?))) else {
            editor.say(w, "Open a Cell to preview a saved scene.");
            return;
        };
        let Some(ticket) = w.peek(editor.generation).map(|g| g.wrapping_add(1)) else { return };
        let text = look::field_text(w, fields.args);
        let poster = w.poster();
        let old = w.peek(cache).flatten();
        w.set(busy, true);
        w.set(editor.generation, ticket);
        w.set(fields.pending, None);
        w.set(visible, None);
        editor.say(w, "Checking the saved region…");
        handle.spawn(async move {
            let result = WorkspacePreview::prepare(engine, poster.clone(), text.clone(), old).await;
            poster.post(move |w| {
                if w.peek(busy).is_none() {
                    return;
                }
                w.set(busy, false);
                if w.peek(editor.generation) != Some(ticket) || w.peek(cache).is_none() {
                    return;
                }
                match result {
                    Ok(picture) if text == look::field_text(w, fields.args) && picture.current(w) => {
                        let count = picture.image.instances.len();
                        w.set_always(cache, Some(picture));
                        w.set(visible, Some(ticket));
                        editor.say(w, format!("Showing {count} placements with the chosen fallback dimensions. Capture the region to edit it."));
                    }
                    other => {
                        w.set_always(cache, None);
                        editor.say(w, other.err().unwrap_or_else(|| "The selection changed. Preview it again.".into()));
                    }
                }
            });
        });
    });
    look::button(w, row, "Close preview", move |w| {
        if let Some(g) = w.peek(editor.generation) {
            w.set(editor.generation, g.wrapping_add(1));
        }
        w.set(visible, None);
        w.set_always(cache, None);
        editor.say(w, "Preview closed.");
    });
    look::keyed(w, parent, move |w| {
        let active = w.get(editor.generation);
        w.get(visible).filter(|g| *g == active).into_iter().collect()
    }, move |w, parent, _| {
        let body = look::column(w, parent, 5.);
        if let Some(picture) = w.peek(cache).flatten() {
            let layer = w.scale_layer(body, picture.image.size);
            w.update_scale_view(layer, picture.image.clone());
            look::paragraph(w, body, look::SMALL, look::MUTED,
                "Saved placement centres in metres. The boxes show the chosen preview dimensions.");
        }
        body
    });
}
