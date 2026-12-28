use super::*;
use lince_controls::theme::Token;

const PARTS: [(&str, &str, u32); 11] = [
    ("system", "System instructions", look::INK),
    ("skills", "Skills", look::token(Token::Connections)),
    (
        "startup",
        "Project and task",
        look::token(Token::ClockOverlap),
    ),
    ("tools", "Tool definitions", look::WARNING),
    (
        "calls",
        "Tool calls",
        look::mixed(Token::Warning, Token::Ink, 6),
    ),
    ("results", "Tool results", look::token(Token::ClockEvent)),
    (
        "summary",
        "Summaries",
        look::mixed(Token::Accent, Token::Ink, 6),
    ),
    ("provider", "Provider replay", look::MUTED),
    ("user", "Your messages", look::ACCENT),
    (
        "assistant",
        "Fiote replies",
        look::mixed(Token::Accent, Token::Surface, 7),
    ),
    ("draft", "Draft", look::DANGER),
];

fn context<'a>(status: &'a Value, thread: &str) -> &'a Value {
    if !thread.is_empty() && text(&status["session"], "thread") == thread {
        &status["session"]["context"]
    } else {
        &Value::Null
    }
}

fn agent_state<'a>(status: &'a Value, thread: &str) -> &'a Value {
    if !thread.is_empty() && text(&status["agent_session"], "thread") == thread {
        &status["agent_session"]["state"]
    } else {
        &Value::Null
    }
}

fn sizes(status: &Value, thread: &str, draft: usize) -> ([u64; 11], u64) {
    let ctx = context(status, thread);
    let bytes = ctx["limit"]
        .as_u64()
        .or_else(|| status["settings"]["context_budget_bytes"].as_u64());
    let reported = agent_state(status, thread)["usage"]["size"]
        .as_u64()
        .filter(|n| *n > 0)
        .map(|n| n.saturating_mul(3));
    let limit = match (bytes, reported) {
        (Some(configured), Some(capacity)) => configured.min(capacity),
        (Some(configured), None) => configured,
        (None, Some(capacity)) => capacity,
        (None, None) => 512 * 1024,
    }
    .max(1);
    let mut counts = PARTS.map(|(key, _, _)| ctx["bytes"][key].as_u64().unwrap_or_default());
    if ctx["bytes"].is_null() {
        let mut present = false;
        for source in array(&status["instructions"]) {
            let body = text(source, "body");
            if body.trim().is_empty() {
                continue;
            }
            counts[0] += body.len() as u64 + if present { 2 } else { 0 };
            present = true;
        }
    }
    counts[10] = draft as u64;
    (counts, limit)
}

fn amount(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else {
        format!("{:.1} KiB", bytes as f64 / 1024.)
    }
}

fn contents(ctx: &Value, key: &str, status: &Value) -> String {
    let mut output = String::new();
    let mut print = |v: &Value| {
        if !v.is_null() && v.as_str() != Some("") {
            if !output.is_empty() {
                output.push_str("\n\n");
            }
            if let Some(text) = v.as_str() {
                output.push_str(text);
            } else {
                output.push_str(&serde_json::to_string_pretty(v).unwrap_or_default());
            }
        }
    };
    match key {
        "system" if ctx["system"].is_string() => print(&ctx["system"]),
        "system" => {
            for source in array(&status["instructions"]) {
                print(&source["body"])
            }
        }
        "skills" | "startup" => {
            for input in array(&ctx["startup"]) {
                if input[0].as_str().is_some_and(|s| s.starts_with("Skill ")) == (key == "skills") {
                    print(&input[0]);
                    print(&input[1]);
                }
            }
        }
        "tools" => print(&ctx["definitions"]),
        "provider" => return "Provider replay and encrypted memory are hidden.".into(),
        _ => {
            for item in array(&ctx["messages"]) {
                match key {
                    "assistant" if item["role"] == "assistant" => print(item),
                    "user" if item["role"] == "user" => print(item),
                    "user" => print(&item["User"]),
                    "assistant" => print(&item["Assistant"]["text"]),
                    "calls" if !array(&item["Assistant"]["calls"]).is_empty() => {
                        print(&item["Assistant"]["calls"])
                    }
                    "results" => print(&item["Tool"]),
                    "summary" => print(&item["Summary"]["text"]),
                    _ => {}
                }
            }
        }
    }
    output
}

fn page_ends(text: &str) -> Vec<usize> {
    let mut ends = vec![0];
    let mut index = 0;
    while index < text.len() {
        index = text.floor_char_boundary((index + 4096).min(text.len()));
        ends.push(index);
    }
    ends
}

pub(super) fn preview(w: &mut World, parent: NodeIdx, text: String) {
    if text.is_empty() {
        caption(w, parent, "No readable content in this snapshot.");
        return;
    }
    let ends = page_ends(&text);
    let pages = ends.len() - 1;
    let at = w.signal(0usize);
    let actions = settings::parts::buttons(w, parent);
    if pages > 1 {
        settings::parts::action_named(w, actions, "‹", "Previous page", move |w| {
            w.set(at, w.peek(at).unwrap_or_default().saturating_sub(1));
        });
        settings::parts::action_named(w, actions, "›", "Next page", move |w| {
            w.set(at, (w.peek(at).unwrap_or_default() + 1).min(pages - 1));
        });
    }
    let text: Arc<str> = text.into();
    let copy = text.clone();
    let button = settings::parts::action_named(w, actions, "Copy", "Copy section", move |w| {
        w.copy_text(&copy)
    });
    settings::parts::guard(w, button);
    let content = look::column(w, parent, 4.);
    w.effect(move |w| {
        let index = w.get(at);
        w.untrack(|w| {
            if pages > 1 {
                let page = format!("Page {} of {pages}", index + 1);
                look::paragraph(w, content, look::SMALL, look::MUTED, &page);
            }
            look::paragraph(
                w,
                content,
                look::SMALL,
                look::INK,
                &text[ends[index]..ends[index + 1]],
            );
        });
    });
}

fn source(w: &mut World, panel: &Panel, fresh: Option<Signal<()>>) -> Option<Arc<Status>> {
    let data = panel.data.borrow().clone()?;
    if let Some(changed) = fresh {
        w.get(changed);
        let draft = panel.fresh.borrow();
        let record = text(&data.visible, "record");
        let matches = if draft.automatic {
            text(&data.visible["intake"], "record") == record
        } else {
            draft.to.len() == 1 && draft.to[0] == record
        };
        if !matches {
            return None;
        }
    }
    Some(data)
}

pub(super) fn mount(
    p: &Rc<Panel>,
    w: &mut World,
    parent: NodeIdx,
    draft: Rc<dyn Fn(&mut World) -> usize>,
    fresh: Option<Signal<()>>,
) {
    let open = w.signal(false);
    let row = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::row()
            .w(Sizing::Fill(1.))
            .h(Sizing::Fixed(22.))
            .align(Align::Start, Align::Centre)
            .gap(8.),
        Visual::NONE,
    );
    let bar = w.node(
        row,
        NodeKind::Box,
        LayoutStyle::row()
            .w(Sizing::Fill(1.))
            .h(Sizing::Fixed(6.))
            .clip(),
        Visual {
            fill: look::BORDER,
            radius: 3.,
            ..Visual::NONE
        },
    );
    let number = look::label(w, row, look::SMALL, look::MUTED, "");
    look::make_button(w, row, Some("Inspect context".into()), move |w| {
        let next = !w.peek(open).unwrap_or(false);
        w.set(open, next);
    });
    let thread = if fresh.is_some() {
        String::new()
    } else {
        p.thread.borrow().clone()
    };
    let panel = p.clone();
    let shown = thread.clone();
    let typing = draft.clone();
    w.effect(move |w| {
        w.get(panel.redraw);
        let expanded = w.get(open);
        let draft = typing(w);
        let data = source(w, &panel, fresh);
        let status = data.as_ref().map_or(&Value::Null, |s| &s.visible);
        let (counts, limit) = sizes(status, &shown, draft);
        let used = counts.iter().sum::<u64>();
        let percent = used.saturating_mul(100) / limit;
        let suffix = if draft == 0 {
            String::new()
        } else {
            format!(" +{draft} B")
        };
        let value = format!("{} {percent}%{suffix}", if expanded { "▾" } else { "▸" });
        let tooltip = format!(
            "Estimated context · {} of {} · {percent}% · draft {draft} B · inspect",
            amount(used),
            amount(limit),
        );
        w.untrack(|w| {
            w.set_text(number, value.into());
            w.rows.handlers.entry(row).or_default().tooltip = Some(tooltip.clone().into());
            w.semantics(
                row,
                Semantics {
                    role: Role::Button,
                    name: Some("Inspect context".into()),
                    value: Some(tooltip.into()),
                    expanded: Some(expanded),
                    ..Default::default()
                },
            );
            for (i, bytes) in counts.into_iter().enumerate() {
                if bytes > 0 {
                    w.node(
                        bar,
                        NodeKind::Box,
                        LayoutStyle::default()
                            .w(Sizing::Fill(bytes as f32))
                            .min_w(2.)
                            .h(Sizing::Fill(1.)),
                        Visual {
                            fill: PARTS[i].2,
                            ..Visual::NONE
                        },
                    );
                }
            }
            if used < limit {
                w.node(
                    bar,
                    NodeKind::Box,
                    LayoutStyle::default().w(Sizing::Fill((limit - used) as f32)),
                    Visual::NONE,
                );
            }
        });
    });
    let slot = look::stack(w, parent);
    let panel = p.clone();
    let captured = panel.clone();
    let scope = thread.clone();
    let snapshot = w.memo(move |w| {
        if !w.get(open) {
            return None;
        }
        w.get(captured.redraw);
        let data = source(w, &captured, fresh);
        let status = data.as_ref().map_or(&Value::Null, |s| &s.visible);
        let ctx = context(status, &scope);
        let agent = agent_state(status, &scope);
        Some((
            status["record"].clone(),
            status["agent"].is_object(),
            ctx["saved_at"].clone(),
            ctx["supplied_at"].clone(),
            ctx["bytes"]
                .is_null()
                .then(|| status["instructions"].clone()),
            sizes(status, &scope, 0),
            agent["usage"].clone(),
            agent["commands"].clone(),
        ))
    });
    w.effect(move |w| {
        if w.read(snapshot).is_some() {
            w.untrack(|w| {
                let data = source(w, &panel, fresh);
                inspector(w, slot, data, &thread, draft.clone());
            });
        }
    });
}

fn inspector(
    w: &mut World,
    slot: NodeIdx,
    data: Option<Arc<Status>>,
    thread: &str,
    draft: Rc<dyn Fn(&mut World) -> usize>,
) {
    let status = data.as_ref().map_or(&Value::Null, |s| &s.visible);
    let ctx = context(status, thread);
    let (counts, limit) = sizes(status, thread, 0);
    let layout = LayoutStyle::column()
        .w(Sizing::Fill(1.))
        .scroll_y()
        .clip()
        .gap(6.)
        .pad(8.);
    let body = w.node(
        slot,
        NodeKind::Scroll,
        layout,
        Visual {
            fill: look::SELECTED,
            radius: 6.,
            ..Visual::NONE
        },
    );
    let item = w.rows.item[body as usize];
    w.effect(move |w| {
        let height = (w.item_size(item)[1] * 0.42).clamp(100., 210.);
        w.set_layout(body, layout.h(Sizing::Fixed(height)));
    });
    caption(
        w,
        body,
        &format!(
            "Estimated input · {} of {} before draft",
            amount(counts.iter().sum()),
            amount(limit)
        ),
    );
    if ctx["bytes"].is_null() {
        caption(
            w,
            body,
            "Preview only. The first request will reflect the selected Fiote, startup data and available tools.",
        );
    } else {
        caption(
            w,
            body,
            "Last request plus your draft. Replies and attachments can change the next request. Binary data and private provider memory are hidden.",
        );
        if array(&ctx["messages"]).is_empty() && text(ctx, "scope").contains("omitted") {
            caption(w, body, text(ctx, "scope"));
        }
    }
    if status["agent"].is_object() {
        let state = agent_state(status, thread);
        let usage = &state["usage"];
        caption(
            w,
            body,
            "The bar estimates what Lince sends. External agents manage their own memory.",
        );
        if let (Some(used), Some(capacity)) = (
            usage["used"].as_u64(),
            usage["size"].as_u64().filter(|n| *n > 0),
        ) {
            caption(
                w,
                body,
                &format!("Agent reports {used} of {capacity} tokens."),
            );
            if array(&state["commands"])
                .iter()
                .any(|c| c["name"] == "compact" && c["input"].is_null())
            {
                caption(w, body, "Lince can ask this agent to compact at 80%.");
            } else {
                caption(w, body, "This agent has no available compaction command.");
            }
        } else {
            caption(
                w,
                body,
                "Without reported usage Lince cannot request automatic compaction.",
            );
        }
    } else {
        caption(
            w,
            body,
            &format!(
                "Automatic compaction starts at {}. The turn budget counts all requests.",
                amount(limit - limit / 5)
            ),
        );
    }
    for (i, (key, title, color)) in PARTS.into_iter().enumerate() {
        if counts[i] == 0 && key != "draft" {
            continue;
        }
        let line = look::column(w, body, 2.);
        let label = look::row(w, line, 6.);
        w.node(
            label,
            NodeKind::Box,
            LayoutStyle::default().fixed(10., 10.),
            Visual {
                fill: color,
                radius: 2.,
                ..Visual::NONE
            },
        );
        look::label(w, label, look::SMALL, look::INK, title);
        if key == "draft" {
            let current = draft.clone();
            w.effect(move |w| {
                let size = current(w);
                w.untrack(|w| caption(w, line, &format!("{size} B")));
            });
        } else {
            let data = data.clone();
            let thread = thread.to_owned();
            settings::parts::closed_named(
                w,
                line,
                &amount(counts[i]),
                &format!("Inspect {title}"),
                move |w, parent| {
                    let status = data.as_ref().map_or(&Value::Null, |s| &s.visible);
                    preview(w, parent, contents(context(status, &thread), key, status));
                },
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_meter_tracks_typing_and_visibly_opens_without_sending_a_message() {
        let host = Rc::new(std::cell::OnceCell::new());
        let mounted = host.clone();
        let mut stage = crate::session::test_stage(
            [420., 480.],
            Rc::new(move |w, item, root| {
                let panel = Panel::new(w, item, "design", "", "");
                panel.thread.replace("a".into());
                let visible = json!({"session":{"thread":"a","context":{
                    "system":"Pinned instructions","bytes":{"system":19},"limit":8192
                }}});
                panel.data.replace(Some(Arc::new(Status {
                    visible,
                    tokens: Default::default(),
                })));
                let col = look::column(w, root, 4.);
                let field = settings::parts::field(w, col, "Draft", "", 4096);
                mount(
                    &panel,
                    w,
                    col,
                    Rc::new(move |w| {
                        w.field_value(field)
                            .map(|(t, _)| t.len())
                            .unwrap_or_default()
                    }),
                    None,
                );
                assert!(mounted.set(field).is_ok());
            }),
        );
        let meter = stage.find(Role::Button, "Inspect context").unwrap();
        let field = *host.get().unwrap();
        stage.w().set_field_text(field, "á");
        stage.pump();
        assert!(
            stage.w().rows.handlers[&meter]
                .tooltip
                .as_deref()
                .unwrap()
                .contains("draft 2 B")
        );
        stage.click(Role::Button, "Inspect context").unwrap();
        assert!(
            stage
                .find(Role::Button, "Inspect System instructions")
                .is_some()
        );
        stage.w().set_field_text(field, "second");
        stage.pump();
        assert!(
            stage.w().rows.handlers[&meter]
                .tooltip
                .as_deref()
                .unwrap()
                .contains("draft 6 B")
        );
        stage.click(Role::Button, "Inspect context").unwrap();
        assert!(
            stage
                .find(Role::Button, "Inspect System instructions")
                .is_none()
        );
        assert_eq!(stage.w().field_text(field), Some("second"));
    }

    #[test]
    fn long_unicode_sections_are_readable_in_pages_and_keep_tool_roles_separate() {
        let text = "😀á".repeat(20_000);
        let ctx = json!({"messages":[{"User":"hello"},{"Assistant":{"text":text,"calls":[{"name":"example"}]}},{"Tool":{"result":"complete"}}]});
        let shown = contents(&ctx, "assistant", &Value::Null);
        let ends = page_ends(&shown);
        assert!(ends.len() > 2);
        let pages = ends
            .windows(2)
            .map(|w| &shown[w[0]..w[1]])
            .collect::<Vec<_>>();
        assert!(pages.iter().all(|p| p.len() <= 4096));
        assert_eq!(pages.join(""), text);
        assert_eq!(contents(&ctx, "user", &Value::Null), "hello");
        assert!(contents(&ctx, "calls", &Value::Null).contains("example"));
        assert!(contents(&ctx, "results", &Value::Null).contains("complete"));
    }

    #[test]
    fn agent_capacity_applies_only_to_the_matching_session() {
        let status =
            json!({"agent_session":{"thread":"one","state":{"usage":{"size":65536,"used":4533}}}});
        assert_eq!(sizes(&status, "one", 0).1, 65536 * 3);
        assert_eq!(sizes(&status, "other", 0).1, 512 * 1024);
    }

    #[test]
    fn drafts_count_utf8_without_reusing_another_threads_context() {
        let s = json!({"settings":{"context_budget_bytes":8192},"session":{"thread":"a","context":{"bytes":{"system":20,"user":55,"results":100},"limit":16384}}});
        let (parts, limit) = sizes(&s, "a", "á".len());
        assert_eq!(parts.iter().sum::<u64>(), 177);
        assert_eq!(limit, 16384);
        let (parts, limit) = sizes(&s, "b", 5);
        assert_eq!(parts.iter().sum::<u64>(), 5);
        assert_eq!(limit, 8192);
    }
}
