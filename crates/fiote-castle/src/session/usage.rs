use super::*;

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

pub(super) fn prompt_sources(
    p: &Rc<Panel>,
    w: &mut World,
    parent: NodeIdx,
    sources: &[Value],
    editor: Option<(&str, &Rc<Cell<NodeIdx>>)>,
) {
    for (i, source) in sources.iter().enumerate() {
        let uid = text(source, "record").to_owned();
        let own = editor
            .filter(|(record, _)| *record == uid)
            .map(|(_, at)| at.clone());
        let name = match text(source, "title") {
            "" => "Untitled Fiote",
            title => title,
        };
        let tone = if i % 2 == 0 {
            look::CONTROL_FILL
        } else {
            look::CONTROL_EDGE
        };
        let rest = Visual {
            fill: tone,
            radius: look::RADIUS,
            ..Visual::NONE
        };
        let block = w.node(
            parent,
            NodeKind::Box,
            LayoutStyle::column().w(Sizing::Fill(1.)).pad(12.).gap(8.),
            rest,
        );
        let header = look::row(w, block, 8.);
        let origin = if i + 1 == sources.len() {
            "Fiote"
        } else {
            "Inherited"
        };
        look::paragraph(
            w,
            header,
            look::SMALL,
            SECONDARY,
            &format!("{origin} · {name}"),
        );
        let content = text(source, "body");
        look::paragraph(
            w,
            block,
            look::BODY,
            look::INK,
            if content.is_empty() {
                "No instructions"
            } else {
                content
            },
        );
        if !uid.is_empty() {
            lince_controls::icon::chevron(w, header, false, SECONDARY);
            let panel = p.clone();
            look::make_button(
                w,
                block,
                Some(format!("Edit instructions for {name}").into()),
                move |w| {
                    if let Some(field) = own
                        .as_ref()
                        .map(|at| at.get())
                        .filter(|&at| w.rows.is_live(at))
                    {
                        w.set_focus(Some(field));
                        w.reveal_after_layout(field);
                    } else {
                        settings::open_fiote(&panel, w, &uid);
                    }
                },
            );
            look::hover_visual(
                w,
                block,
                rest,
                Visual {
                    fill: look::SELECTED,
                    ..rest
                },
            );
        }
    }
}

pub(super) fn instructions(
    p: &Rc<Panel>,
    w: &mut World,
    body: NodeIdx,
    status: Arc<Status>,
    thread: &str,
) {
    let prompt = &status.visible["session"];
    if text(prompt, "thread") != thread {
        caption(w, body, "Available after the first reply.");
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
    let panel = p.clone();
    let expanded = w.signal(false);
    let shown = plain(w, body, "Show context", move |w| {
        let open = w.peek(expanded).unwrap_or(false);
        w.set(expanded, !open);
    });
    let more = look::stack(w, body);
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
            let prompt = &status.visible["session"];
            prompt_sources(&panel, w, more, array(&prompt["sources"]), None);
            let context = &prompt["context"];
            if !context.is_null() {
                caption(w, more, text(context, "scope"));
                for (key, said) in [
                    ("messages", "Messages"),
                    ("startup", "Startup"),
                    ("definitions", "Tool definitions"),
                    ("tools", "What it may use"),
                    ("task", "Task"),
                    ("activation", "Started by"),
                    ("children", "Side threads"),
                ] {
                    let item = &context[key];
                    if item.is_null() || item.as_array().is_some_and(Vec::is_empty) {
                        continue;
                    }
                    let data = status.clone();
                    settings::parts::closed_named(
                        w,
                        more,
                        said,
                        &format!("Inspect {said}"),
                        move |w, parent| {
                            let value = &data.visible["session"]["context"][key];
                            let shown = value.as_str().map(str::to_owned).unwrap_or_else(|| {
                                serde_json::to_string_pretty(value).unwrap_or_default()
                            });
                            meter::preview(w, parent, shown);
                        },
                    );
                }
            }
        });
    });
}

pub(super) fn reports(w: &mut World, body: NodeIdx, s: &Value) {
    let reports = s["usage"].clone();
    settings::parts::closed_row(w, body, "Requests and costs", move |w, body| {
        report(w, body, &reports);
    });
}

fn report(w: &mut World, body: NodeIdx, usage: &Value) {
    let reports = array(usage);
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
            let mut details = Vec::new();
            if let Some(tier) = r["service_tier"].as_str() {
                details.push(format!("Tier {tier}"));
            }
            if let Some(cached) = r["cached_input_tokens"].as_u64() {
                details.push(format!("{cached} cached input tokens"));
            }
            if let Some(reasoning) = r["reasoning_tokens"].as_u64() {
                details.push(format!("{reasoning} reasoning tokens"));
            }
            if !details.is_empty() {
                lines.push(details.join(" · "));
            }
            if let Some(rate) = status_bar::speed(r) {
                lines.push(format!("Output speed · {rate:.1} tokens/s"));
            }
            let timing = &r["timing"];
            if timing.is_object() {
                for keys in [
                    [
                        ("prepare_ms", "Prepare"),
                        ("provider_ms", "Provider"),
                        ("preceding_timeline_ms", "Tool timeline"),
                    ],
                    [
                        ("first_text_ms", "First text"),
                        ("last_text_ms", "Last text"),
                        ("first_save_ms", "First save"),
                    ],
                ] {
                    let row = keys
                        .into_iter()
                        .filter_map(|(key, label)| {
                            timing[key].as_u64().map(|ms| format!("{label} {ms} ms"))
                        })
                        .collect::<Vec<_>>();
                    if !row.is_empty() {
                        lines.push(row.join(" · "));
                    }
                }
                lines.push(format!(
                    "{} text updates · {} saves · {} ms saving",
                    timing["updates"], timing["saves"], timing["save_ms"]
                ));
            }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn narrow_thread_details_show_one_page_of_a_long_message_at_a_time() {
        let mut stage = test_stage(
            [230., 420.],
            Rc::new(|w, item, root| {
                let panel = Panel::new(w, item, "design", "", "");
                let status = Arc::new(Status {
                    visible: json!({"session":{"thread":"design","context":{
                        "messages":[{"User":"ab ".repeat(3500)}]
                    }}}),
                    tokens: Default::default(),
                });
                let (_, body) = scroll_page(w, root);
                instructions(&panel, w, body, status, "design");
            }),
        );
        stage
            .click(Role::Button, "Show instructions and context")
            .unwrap();
        assert!(stage.find(Role::Button, "Next page").is_none());
        stage.click(Role::Button, "Inspect Messages").unwrap();
        for name in ["Previous page", "Next page", "Copy section"] {
            let node = stage.find(Role::Button, name).unwrap();
            let [x, _, width, _] = stage.node_rect(node).unwrap();
            assert!(x >= 0. && x + width <= 230., "{name} at {x} width {width}");
        }
        assert!(stage.find(Role::Label, "Page 1 of 3").is_some());
        stage.click(Role::Button, "Next page").unwrap();
        assert!(stage.find(Role::Label, "Page 1 of 3").is_none());
        assert!(stage.find(Role::Label, "Page 2 of 3").is_some());
        stage.click(Role::Button, "Previous page").unwrap();
        assert!(stage.find(Role::Label, "Page 1 of 3").is_some());
    }
}
