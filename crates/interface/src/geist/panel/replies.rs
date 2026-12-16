//! Keep an asynchronous receipt visible without letting it select a different
//! binding, approval ticket or training job after the person changed targets.
use super::*;

pub(super) struct Target {
    selection: Option<blake3::Hash>,
    inspect: bool,
    refresh: bool,
    coverage: bool,
    job: bool,
    prepare: Option<Arc<Value>>,
}

fn selection(w: &World, e: Editor) -> Option<blake3::Hash> {
    let mut hash = blake3::Hasher::new();
    for field in [e.draft, e.event, e.binding, e.ticket, e.model, e.job] {
        let text = w.field_text(field)?;
        hash.update(&(text.len() as u64).to_le_bytes());
        hash.update(text.as_bytes());
    }
    Some(hash.finalize())
}

impl Target {
    pub(super) fn capture(
        w: &World,
        e: Editor,
        request: &Request,
        prepare: Option<Arc<Value>>,
    ) -> Self {
        Self {
            selection: selection(w, e),
            inspect: matches!(
                request,
                Request::Inspect { .. }
                    | Request::ImportBinding { .. }
                    | Request::Retarget { .. }
                    | Request::OutputSignal { .. }
                    | Request::Migrate { .. }
            ),
            job: matches!(request, Request::Train {operation, ..}
                if operation != "DescribeProvider" && operation.get("Prepare").is_none()),
            refresh: matches!(request, Request::Rehearse { .. } | Request::Plan { .. }),
            coverage: matches!(request, Request::Coverage),
            prepare,
        }
    }

    pub(super) fn apply(
        self,
        w: &mut World,
        e: Editor,
        value: Arc<Value>,
        text: Arc<str>,
        catalogue: Arc<Catalogue>,
    ) {
        w.set(e.page, 0);
        w.set(e.formatted, text);
        if self.selection.is_none() || selection(w, e) != self.selection {
            // The caller may already have installed an inert revision. Keep
            // its receipt for inspection, with no selectable destinations.
            w.set_always(e.catalogue, Arc::new(Catalogue::default()));
            w.set(e.reply, Arc::new(Value::Null));
            e.say(w, "The response is for an earlier selection. Your edits have been kept. Check the receipt below.");
            return;
        }
        w.set_always(e.catalogue, catalogue);
        if let Some(inputs) = self.prepare {
            w.set(e.project, Some((inputs, value.clone())));
        }
        if self.inspect && value["draft"].is_object() {
            put(w, e.draft, &value["draft"]);
            w.set(e.view, Arc::new(value["draft"].clone()));
        } else if (self.inspect || self.refresh)
            && let Ok(current) = parse(w, e.draft)
        {
            w.set(e.view, Arc::new(current));
        }
        if value["binding"]["uid"].is_string() {
            if parse(w, e.binding).ok().as_ref() != Some(&value["binding"]) {
                w.set_field_text(e.ticket, "");
            }
            put(w, e.binding, &value["binding"]);
        }
        if let Some(ticket) = value["ticket"]
            .as_str()
            .or_else(|| value["pending"].as_str())
        {
            w.set_field_text(e.ticket, ticket);
        }
        if let Some(artifact) = value["artifact"].as_str() {
            w.set_field_text(e.model, artifact);
        }
        if self.job
            && let Some(id) = value["id"].as_str()
        {
            w.set_field_text(e.job, id);
        }
        e.say(
            w,
            value[if self.coverage { "summary" } else { "status" }]
                .as_str()
                .unwrap_or("Ready. Inspect the response below."),
        );
        w.set(e.reply, value);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_content::{
        harness::{StageDouble, headless_content},
        vocab::Lod,
    };

    #[test]
    fn editing_the_draft_or_any_target_keeps_late_receipts_read_only() {
        let (content, block) =
            headless_content(lince_stage::text::font::ui_font_db().unwrap()).unwrap();
        let mut stage = StageDouble::new(content, block, [1024., 768.]);
        let editor = Rc::new(std::cell::Cell::new(None));
        let mount = editor.clone();
        stage.w().add_item(
            1,
            "Behavior",
            Rc::new(move |w, _, root| {
                mount.set(Some(build(w, root, None)));
            }),
        );
        stage.place(1, [10., 10.], [420., 740.], Lod::Live);
        stage.attach();
        stage.pump();
        let e = editor.get().unwrap();
        let w = stage.w();
        let initial = look::field_text(w, e.draft);
        let req =
            serde_json::from_value(json!({"do":"inspect","binding":{"uid":"test","revision":1}}))
                .unwrap();
        let result = json!({"draft":{"name":"Previous"},"binding":{"uid":"old","revision":1},
                          "ticket":"stale","artifact":"earlier","status":"enabled"});
        for field in [e.draft, e.event, e.binding, e.ticket, e.model, e.job] {
            let original = look::field_text(w, field);
            let target = Target::capture(w, e, &req, None);
            w.set_field_text(field, "edited");
            let before = selection(w, e).unwrap();
            let (value, text) = pages(result.clone());
            target.apply(w, e, value, text, Arc::new(Catalogue::default()));
            assert_eq!(selection(w, e), Some(before));
            assert!(w.peek(e.reply).unwrap().is_null());
            assert!(w.peek(e.formatted).unwrap().contains("earlier"));
            assert!(w.peek(e.status).unwrap().contains("kept"));
            w.set_field_text(field, &original);
        }
        assert_eq!(look::field_text(w, e.draft), initial);
        put(w, e.binding, &json!({"uid":"new","revision":2}));
        w.set_field_text(e.ticket, "approval");
        let target = Target::capture(w, e, &req, None);
        let (value, text) = pages(json!({"binding":{"uid":"fresh","revision":3}}));
        target.apply(w, e, value, text, Arc::new(Catalogue::default()));
        assert_eq!(parse(w, e.binding).unwrap()["uid"], "fresh");
        assert!(look::field_text(w, e.ticket).is_empty());
        let mut broken = parse(w, e.draft).unwrap();
        broken["reads"] = json!("malformed");
        put(w, e.draft, &broken);
        e.update(w, |_, _| {
            panic!("invalid map must never reach an editing helper")
        });
        assert_eq!(parse(w, e.draft).unwrap(), broken);
    }
}
