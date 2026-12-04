//! Account-private details of the displayed conversation.
use super::*;

pub(super) fn details(p: &Rc<Panel>, w: &mut World, body: NodeIdx, s: &Value, thread: &str) {
    if thread.is_empty() {
        return;
    }
    let task = array(&s["tasks"])
        .iter()
        .find(|t| text(t, "thread") == thread);
    let activity = array(&s["agent_activity"])
        .iter()
        .find(|a| text(a, "thread") == thread);
    if let Some(task) = task {
        let label = [text(task, "state"), text(task, "detail")]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" · ");
        caption(w, body, &label);
    } else if let Some(activity) = activity {
        caption(w, body, text(activity, "title"));
    } else if array(&s["running"])
        .iter()
        .any(|r| r.as_str() == Some(thread))
    {
        caption(w, body, "Fiote is working…");
    }
    let prompt = &s["session"];
    if text(prompt, "thread") == thread {
        let expanded = w.signal(false);
        look::button(w, body, "View instructions and context", move |w| {
            let open = w.peek(expanded).unwrap_or(false);
            w.set(expanded, !open);
        });
        let prompt = prompt.clone();
        w.effect(move |w| {
            if !w.get(expanded) {
                return;
            }
            if prompt["changed"] == true {
                caption(w, body, "The pinned instructions have changed.");
            }
            for source in array(&prompt["sources"]) {
                look::label(w, body, look::BODY, look::INK, text(source, "title"));
                caption(w, body, text(source, "body"));
            }
            let context = &prompt["context"];
            if !context.is_null() {
                for key in [
                    "scope",
                    "tools",
                    "task",
                    "activation",
                    "messages",
                    "children",
                ] {
                    if let Some(value) = context.get(key).filter(|v| !v.is_null()) {
                        let shown = value
                            .as_str()
                            .map(str::to_owned)
                            .unwrap_or_else(|| value.to_string());
                        caption(w, body, &format!("{key} · {shown}"));
                    }
                }
            }
        });
        p.send_button(
            w,
            body,
            "Apply current instructions",
            "RefreshInstructions",
            p.fields(json!({"thread":thread})),
        );
    }
    look::label(
        w,
        body,
        look::BODY,
        look::INK,
        "Reported usage · private to this account",
    );
    let reports = array(&s["usage"]);
    if reports.is_empty() {
        caption(w, body, "Usage and cost unavailable");
    }
    for r in reports.iter().rev().take(16) {
        let count = |key: &str| {
            r[key]
                .as_u64()
                .map(|n| n.to_string())
                .unwrap_or_else(|| "unavailable".into())
        };
        let time = r["updated_ms"]
            .as_i64()
            .and_then(chrono::DateTime::from_timestamp_millis)
            .map(|t| t.format("%Y-%m-%d %H:%M UTC").to_string())
            .unwrap_or_default();
        let mut lines = vec![format!(
            "{} · {} · {time}",
            text(r, "source"),
            text(r, "scope")
        )];
        if !r["context_used"].is_null() || !r["context_capacity"].is_null() {
            lines.push(format!(
                "Context · {} / {} tokens",
                count("context_used"),
                count("context_capacity")
            ));
        }
        if text(r, "scope") == "request" {
            lines.push(format!(
                "Input {} · output {} · total {} tokens",
                count("input_tokens"),
                count("output_tokens"),
                count("total_tokens")
            ));
        }
        let cost = &r["cost"];
        lines.push(if cost.is_object() {
            format!(
                "{} cost · {} {}",
                if cost["estimated"] == true {
                    "Estimated"
                } else {
                    "Reported"
                },
                cost["amount"],
                text(cost, "currency")
            )
        } else {
            "Cost unavailable".into()
        });
        caption(w, body, &lines.join("\n"));
    }
}
