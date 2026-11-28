use super::*;

/// Keep the scope of each outstanding answer until that particular request changes.
pub(super) fn mount(p: &Rc<Panel>, w: &mut World, body: NodeIdx) {
    let owner = w.current_scope();
    let cards = RefCell::new(BTreeMap::new());
    let p = p.clone();
    w.effect(move |w| {
        w.get(p.redraw);
        w.get(p.target_changed);
        w.untrack(|w| {
            let status = p.data.borrow().clone();
            let current = p.thread.borrow().clone();
            let mut cards = cards.borrow_mut();
            let requests = status
                .as_ref()
                .map(|s| array(&s.visible["questions"]))
                .unwrap_or(&[]);
            cards.retain(|id, (old, scope)| {
                let present = requests.iter().any(|q| {
                    text(q, "thread") == current
                        && text(&q["request"], "id") == id
                        && &q["request"] == old
                });
                if !present {
                    w.dispose(*scope);
                }
                present
            });
            for q in requests.iter().filter(|q| text(q, "thread") == current) {
                let request = &q["request"];
                let id = text(request, "id");
                if id.is_empty() || cards.contains_key(id) {
                    continue;
                }
                let scope = w.new_scope_in(owner);
                w.within(scope, |w| card(&p, w, body, request));
                cards.insert(id.to_owned(), (request.clone(), scope));
            }
        });
    });
}
fn card(p: &Rc<Panel>, w: &mut World, body: NodeIdx, question: &Value) {
    let id = text(question, "id");
    look::label(w, body, look::SMALL, look::MUTED, "Private agent interaction");
    look::label(w, body, look::BODY, look::INK, text(question, "prompt"));
    let form = if question["schema"].is_null() {
        Ok(None)
    } else {
        lince_controls::question_form(w, body, &question["schema"].to_string(), None).map(Some)
    };
    if let Err(e) = &form {
        caption(w, body, e);
    }
    if let Some(url) = question["url"].as_str() {
        if let Some((_, rest)) = url.split_once("://") {
            let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
            caption(w, body, &format!("Destination · {host}"));
        }
        let url = url.to_owned();
        let link = w.ext::<lince_content::markdown::OpenLink>();
        if let Some(link) = link {
            let url = url.clone();
            let widget = look::button(w, body, "Open requested page", |_| {});
            w.on_click(
                widget,
                lince_content::rows::Action::Fn(Rc::new(move |w, node| (link.0)(w, node, &url))),
            );
        }
        {
            p.button(w, body, "Copy requested URL", move |_, w| w.copy_text(&url));
        }
    }
    let qid = id.to_owned();
    if let Ok(form) = form && (form.is_some() || question["url"].is_string()) {
        let label = if form.is_some() { "Submit answers" } else { "Continue after browser interaction" };
        p.button(w, body, label, move |p, w| {
            let content = match &form {
                None => None,
                Some(form) => match form
                    .answers(w)
                    .and_then(|s| serde_json::from_str::<Value>(&s).map_err(|e| e.to_string()))
                {
                    Ok(value) => Some(value),
                    Err(e) => {
                        w.set(p.status, e.into());
                        return;
                    }
                },
            };
            p.call(
                w,
                "AgentQuestionAnswer",
                p.fields(json!({"request":qid,"answer":{"action":"accept","content":content}})),
            );
        });
    }
    for (label, action) in [("Decline", "decline"), ("Cancel", "cancel")] {
        p.send_button(
            w,
            body,
            label,
            "AgentQuestionAnswer",
            p.fields(json!({"request":id,"answer":{"action":action}})),
        );
    }
}
