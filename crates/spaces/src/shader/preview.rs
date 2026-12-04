//! The Stage owns the preview image. Its Content node, lookup and compiler
//! findings belong to this Castle's open Record and document.
use super::*;
use lince_content::{effect_preview::Preview, world::ShellEvent};

const SIZE: [u32; 2] = [384, 216];

#[derive(Clone)]
struct Frame {
    preview: Preview,
    embedded: Embedded,
    edited_program: bool,
}

impl PartialEq for Frame {
    fn eq(&self, other: &Self) -> bool {
        self.preview == other.preview
            && self.edited_program == other.edited_program
            && match (&self.embedded, &other.embedded) {
                (Embedded::Stage(a), Embedded::Stage(b)) => a == b,
                (Embedded::Mesh { revision: a, .. }, Embedded::Mesh { revision: b, .. }) => a == b,
                _ => false,
            }
    }
}

impl Castle {
    pub(super) fn preview_pane(self: &Rc<Self>, w: &mut World, parent: NodeIdx) {
        let Some(doc) = self.document.borrow().as_ref().map(|d| d.doc.clone()) else {
            return;
        };
        let pulse = editor::pulse(w, &doc);
        let note = w.signal(Arc::<str>::from(""));
        let frame = w.signal(None::<Frame>);
        let numeric = self.numeric.borrow().as_ref().map(|r| r.id);
        let castle = self.clone();
        let edited = doc.clone();
        w.effect(move |w| {
            w.get(pulse);
            w.get(castle.quantity);
            let (enabled, frozen) = (castle.host.preferences)(w);
            if !enabled {
                w.set(frame, None);
                w.set(note, Arc::from("Shader effects are switched off."));
                editor::mark_lines(w, &edited, vec![]);
                return;
            }
            if let Some(id) = numeric {
                let _ = w.run_state(id);
            }
            let castle = castle.clone();
            let edited = edited.clone();
            let timer = w.after(160_000_000, move |w| {
                if !w.rt.signal_alive(frame.id) {
                    return;
                }
                match castle.embedded(w, frozen) {
                    Ok(next) if w.peek(frame).flatten().as_ref() != Some(&next) => {
                        editor::mark_lines(w, &edited, vec![]);
                        w.set(note, Arc::from("Preparing preview…"));
                        w.set(frame, Some(next));
                    }
                    Ok(_) => {}
                    Err(reason) => {
                        editor::mark_lines(w, &edited, vec![]);
                        w.set(frame, None);
                        w.set(note, reason.into());
                    }
                }
            });
            w.on_cleanup(move |w| w.cancel_timer(timer));
        });
        let holder = w.node(
            parent,
            NodeKind::Box,
            LayoutStyle::column()
                .w(Sizing::Fill(1.))
                .h(Sizing::Fit)
                .clip(),
            Visual::NONE,
        );
        let item = self.item;
        w.effect(move |w| {
            let Some(f) = w.get(frame) else { return };
            let style = LayoutStyle::default()
                .w(Sizing::Fill(1.))
                .max_w(SIZE[0] as f32)
                .h(Sizing::Fixed(SIZE[1] as f32));
            match f.embedded {
                Embedded::Stage(adapted) => {
                    if w.effect_preview_adapted(holder, style, Visual::NONE, &f.preview, &adapted)
                        .is_none()
                    {
                        w.set(note, Arc::from("The Stage could not open this preview."));
                    }
                }
                Embedded::Mesh { mount, .. } => {
                    w.set(note, Arc::from(""));
                    mount(w, item, holder);
                }
            }
        });
        let checked_doc = doc.clone();
        w.on_shell(Rc::new(move |w, ev| {
            let ShellEvent::EffectChecked {
                effect,
                revision,
                diagnostics,
            } = ev
            else {
                return;
            };
            let Some(f) = w.peek(frame).flatten() else {
                return;
            };
            if !matches!(f.embedded, Embedded::Stage(_))
                || f.preview.report() != (*effect, *revision)
            {
                return;
            }
            if f.edited_program && checked_doc.borrow().text() == f.preview.text.as_ref() {
                let marks = diagnostics
                    .iter()
                    .filter_map(|d| Some((d.line?.checked_sub(1)?, Arc::from(d.message.as_ref()))))
                    .collect();
                editor::mark_lines(w, &checked_doc, marks);
            }
            let text = if diagnostics.is_empty() {
                String::from("Preview ready")
            } else {
                diagnostics
                    .iter()
                    .take(8)
                    .map(|d| match (d.line, d.column) {
                        (Some(l), Some(c)) => format!("{l}:{c} · {}", d.message),
                        (Some(l), None) => format!("Line {l} · {}", d.message),
                        _ => d.message.to_string(),
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            };
            w.set(note, text.into());
        }));
        w.on_cleanup(move |w| editor::mark_lines(w, &doc, vec![]));
        look::status(w, parent, "Shader preview", move |w| w.get(note));
    }

    fn embedded(&self, w: &mut World, frozen: bool) -> Result<Frame, String> {
        self.capture();
        let live = self.live.borrow();
        let (_, uid, _, qty) = live.as_ref().ok_or("Choose an authorized Record first.")?;
        let saved = self.saved.borrow();
        let draft = saved
            .drafts
            .back()
            .filter(|d| d.uid == *uid && d.organ == saved.organ)
            .ok_or("This draft belongs to a different Record.")?;
        if draft.json.is_some() {
            return Err("Apply the catalog changes to preview the edited program.".into());
        }
        let quantity = draft.quantity.as_deref().unwrap_or(qty);
        let readings = self.draft_readings(w, draft);
        let name = (self.host.selected)(&draft.catalog, &draft.effect, quantity, &readings)?;
        let text = draft.catalog["effects"][&draft.effect]["effect"]["programs"][&name]
            .as_str()
            .ok_or("The selected program is missing.")?;
        let embedded = (self.host.embedded)(
            &draft.catalog,
            &draft.effect,
            text,
            quantity,
            SIZE,
            &readings,
            frozen,
        )?;
        let source_id = match &embedded {
            Embedded::Stage(a) => ("stage", a.steps, lince_wire::source_revision(&a.program)),
            Embedded::Mesh { revision, .. } => ("mesh", 0, *revision),
        };
        let identity = serde_json::json!([
            "embedded-castle",
            self.item,
            w.cell_source(self.item).map(|s| s.as_ref()),
            draft.organ,
            uid,
            draft.effect,
            name,
            source_id
        ]);
        let preview = Preview {
            text: text.into(),
            size: SIZE,
            frozen,
            effect: lince_wire::source_revision(&identity.to_string()),
        };
        Ok(Frame {
            preview,
            embedded,
            edited_program: name == draft.program,
        })
    }
}
