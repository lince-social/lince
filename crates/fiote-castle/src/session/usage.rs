//! Account-private details of the displayed conversation: its instructions and what it used.
use super::*;

/// What the thread is doing now, in words: its task, an agent's activity, or a reply running.
pub(super) fn doing(w: &mut World, body: NodeIdx, s: &Value, thread: &str) {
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
}

/// **Instructions**: what this thread started with, ancestor first, and the context sent; once
/// they changed, **Use the new instructions**.
pub(super) fn instructions(p: &Rc<Panel>, w: &mut World, body: NodeIdx, s: &Value, thread: &str) {
    let prompt = &s["session"];
    if text(prompt, "thread") != thread {
        // Nothing was sent yet: the thread takes its Fiotes' instructions at its first reply.
        caption(
            w,
            body,
            "Taken from its Fiotes' instructions, ancestor first, when it first answers.",
        );
        return;
    }
    let sources = array(&prompt["sources"]);
    let names: Vec<&str> = sources
        .iter()
        .map(|source| text(source, "title"))
        .filter(|t| !t.is_empty())
        .collect();
    caption(
        w,
        body,
        &if names.is_empty() {
            "No instructions".to_owned()
        } else {
            names.join(" · ")
        },
    );
    if prompt["changed"] == true {
        caption(w, body, "The instructions changed since this thread began.");
        p.send_button(
            w,
            body,
            "Use the new instructions",
            "RefreshInstructions",
            p.fields(json!({"thread":thread})),
        );
    }
    let expanded = w.signal(false);
    let shown = plain(w, body, "Show instructions and context", move |w| {
        let open = w.peek(expanded).unwrap_or(false);
        w.set(expanded, !open);
    });
    let more = look::stack(w, body);
    let prompt = prompt.clone();
    w.effect(move |w| {
        let open = w.get(expanded);
        w.untrack(|w| {
            w.semantics(
                shown,
                Semantics {
                    role: Role::Button,
                    name: Some("Show instructions and context".into()),
                    expanded: Some(open),
                    ..Default::default()
                },
            );
            if !open {
                return;
            }
            for source in array(&prompt["sources"]) {
                look::label(w, more, look::BODY, look::INK, text(source, "title"));
                caption(w, more, text(source, "body"));
            }
            let context = &prompt["context"];
            if !context.is_null() {
                for (key, said) in [
                    ("scope", "Scope"),
                    ("tools", "What it may use"),
                    ("task", "Task"),
                    ("activation", "Started by"),
                    ("messages", "Messages"),
                    ("children", "Side threads"),
                ] {
                    if let Some(value) = context.get(key).filter(|v| !v.is_null()) {
                        let shown = value
                            .as_str()
                            .map(str::to_owned)
                            .unwrap_or_else(|| value.to_string());
                        caption(w, more, &format!("{said} · {shown}"));
                    }
                }
            }
        });
    });
}

/// **Use**: context used of its limit, tokens per reply, cost when reported; "Not reported" when
/// it is unknown. Private to this account.
pub(super) fn report(w: &mut World, body: NodeIdx, s: &Value) {
    let reports = array(&s["usage"]);
    if reports.is_empty() {
        caption(w, body, "Not reported");
    }
    for r in reports.iter().rev().take(16) {
        let count = |key: &str| {
            r[key]
                .as_u64()
                .map(|n| n.to_string())
                .unwrap_or_else(|| "Not reported".into())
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
                "Context · {} of {} tokens",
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
            "Cost · Not reported".into()
        });
        caption(w, body, &lines.join("\n"));
    }
    caption(w, body, "Private to this account.");
}
