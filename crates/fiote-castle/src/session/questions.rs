use super::*;

/// A private question from an agent: its prompt, its form or the page it asks to open, and its
/// answers. The asking strip shows it; a question that changes is a new card.
pub(super) fn card(p: &Rc<Panel>, w: &mut World, body: NodeIdx, actor: &str, question: &Value) {
    // Answers, permission choices and sign-in URLs share the same scope.
    let body = operator_group(w, body);
    let id = text(question, "id");
    look::label(
        w,
        body,
        look::SMALL,
        look::MUTED,
        "Private agent interaction",
    );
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
        p.browser(w, body, "Open requested page", &url);
        {
            p.button(w, body, "Copy requested URL", move |_, w| w.copy_text(&url));
        }
    }
    let qid = id.to_owned();
    let record = actor.to_owned();
    if let Ok(form) = form
        && (form.is_some() || question["url"].is_string())
    {
        let label = if form.is_some() {
            "Submit answers"
        } else {
            "Continue after browser interaction"
        };
        p.operator_button(w, body, label, move |p, w| {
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
            strip::answer(
                p, w,
                "AgentQuestionAnswer",
                json!({"record":record,"request":qid,"answer":{"action":"accept","content":content}}),
            );
        });
    }
    for (label, action) in [("Decline", "decline"), ("Cancel", "cancel")] {
        let fields = json!({"record":actor, "request":id,"answer":{"action":action}});
        p.operator_button(w, body, label, move |p, w| {
            strip::answer(p, w, "AgentQuestionAnswer", fields.clone())
        });
    }
}
