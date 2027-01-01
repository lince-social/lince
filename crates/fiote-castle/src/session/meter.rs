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

fn external(status: &Value, thread: &str) -> bool {
    status["agent"].is_object() || agent_state(status, thread).is_object()
}

fn reported(status: &Value, thread: &str) -> (Option<u64>, Option<u64>) {
    if thread.is_empty() {
        return (None, None);
    }
    let agent = &agent_state(status, thread)["usage"];
    if agent.is_object() {
        return (
            agent["used"].as_u64(),
            agent["size"].as_u64().filter(|n| *n > 0),
        );
    }
    if text(&status["session"], "thread") != thread {
        return (None, None);
    }
    let Some(last) = array(&status["usage"])
        .iter()
        .rev()
        .find(|r| r["scope"] == "request" || r["scope"] == "cumulative session")
    else {
        return (None, None);
    };
    let used = last["context_used"]
        .as_u64()
        .or_else(|| last["total_tokens"].as_u64())
        .or_else(|| {
            last["input_tokens"]
                .as_u64()
                .map(|n| n.saturating_add(last["output_tokens"].as_u64().unwrap_or(0)))
        });
    (used, last["context_capacity"].as_u64().filter(|n| *n > 0))
}

fn measured(status: &Value, thread: &str, counts: &[u64; 11]) -> bool {
    context(status, thread)["bytes"].is_object()
        || counts[0] > 0
        || reported(status, thread).0.is_some()
}

fn percentage(used: u64, limit: u64) -> String {
    let percent = used.saturating_mul(100) / limit;
    if used != 0 && percent == 0 {
        "<1%".into()
    } else {
        format!("{percent}%")
    }
}

fn sizes(status: &Value, thread: &str, draft: usize) -> ([u64; 11], u64) {
    let ctx = context(status, thread);
    let bytes = ctx["limit"]
        .as_u64()
        .or_else(|| status["settings"]["context_budget_bytes"].as_u64());
    let configured = bytes.map(|bytes| (bytes / 3).max(1));
    let limit = match (configured, reported(status, thread).1) {
        (Some(configured), Some(capacity)) => configured.min(capacity),
        (Some(configured), None) => configured,
        (None, Some(capacity)) => capacity,
        (None, None) => 512 * 1024 / 3,
    };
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

fn tokens(bytes: u64) -> u64 {
    bytes.div_ceil(3)
}

fn amount(count: u64) -> String {
    format!("{count} {}", if count == 1 { "token" } else { "tokens" })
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
    let data = panel.data.borrow().clone();
    if let Some(changed) = fresh {
        w.get(changed);
        let dashboard = w.get(panel.dashboards);
        let draft = panel.fresh.borrow();
        let selected = data
            .as_ref()
            .and_then(|s| new_thread::recipient(&draft, &s.visible))
            .or_else(|| new_thread::recipient(&draft, &dashboard.as_ref()?.visible))?;
        return dashboard
            .iter()
            .chain(data.iter())
            .find(|s| text(&s.visible, "record") == selected && s.visible["session"].is_null())
            .cloned();
    }
    let data = data?;
    let thread = panel.thread.borrow();
    let status = &data.visible;
    let target = w.get(panel.inspected_fiote);
    if thread.is_empty()
        || (!target.is_empty() && target != text(status, "record"))
        || *panel.data_thread.borrow() != *thread
        || (status["session"].is_object() && text(&status["session"], "thread") != *thread)
        || (status["agent_session"].is_object()
            && text(&status["agent_session"], "thread") != *thread)
    {
        return None;
    }
    Some(data)
}

pub(super) fn mount(
    p: &Rc<Panel>,
    w: &mut World,
    parent: NodeIdx,
    _below: NodeIdx,
    draft: Rc<dyn Fn(&mut World) -> usize>,
    fresh: Option<Signal<()>>,
) {
    let open = w.signal(false);
    let row = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::row()
            .min_h(look::MIN_TARGET)
            .min_w(32.)
            .pad_xy(6., 3.)
            .align(Align::Centre, Align::Centre),
        Visual::NONE,
    );
    let number = look::label(w, row, look::SMALL, look::INK, "");
    look::hover_visual(
        w,
        row,
        Visual::NONE,
        Visual {
            fill: look::HOVER,
            radius: look::RADIUS,
            ..Visual::NONE
        },
    );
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
        let (actual, capacity) = reported(status, &shown);
        let draft = tokens(draft as u64);
        let before = actual
            .unwrap_or_else(|| tokens(counts[..10].iter().copied().fold(0, u64::saturating_add)));
        let used = before.saturating_add(draft);
        let known = measured(status, &shown, &counts);
        let percent = percentage(used, limit);
        let budget = if capacity == Some(limit) { "" } else { "≈" };
        let value = if known { percent.clone() } else { "—".into() };
        let tooltip = if known {
            let label = if actual.is_some() && draft == 0 {
                "Reported context"
            } else {
                "Estimated context"
            };
            format!(
                "{label} · {} of {budget}{} · {percent}\n{} remaining · draft ≈{}",
                amount(used),
                amount(limit),
                amount(limit.saturating_sub(used)),
                amount(draft)
            )
        } else {
            format!("Context unavailable · draft ≈{}", amount(draft))
        };
        w.untrack(|w| {
            w.set_text(number, value.into());
            look::tip(w, row, &tooltip, true);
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
        });
    });
    let owner = p.item;
    let overlay = p.overlay.get().unwrap_or(parent);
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
            external(status, &scope),
            ctx["fiote"].clone(),
            ctx["saved_at"].clone(),
            ctx["supplied_at"].clone(),
            ctx["bytes"]
                .is_null()
                .then(|| status["instructions"].clone()),
            sizes(status, &scope, 0),
            reported(status, &scope),
            agent["usage"].clone(),
            agent["commands"].clone(),
        ))
    });
    w.effect(move |w| {
        if !w.get(open) {
            return;
        }
        let panel = panel.clone();
        let thread = thread.clone();
        let draft = draft.clone();
        w.untrack(|w| {
            let backdrop = w.owner_node(
                overlay,
                NodeKind::Box,
                LayoutStyle::column()
                    .w(Sizing::Fill(1.))
                    .h(Sizing::Fill(1.))
                    .align(Align::Centre, Align::Centre),
                Visual {
                    fill: look::SCRIM,
                    ..Visual::NONE
                },
            );
            let close = move |w: &mut World| {
                w.set(open, false);
                if w.rows.is_live(row) {
                    w.set_focus(Some(row));
                }
            };
            w.on_click(
                backdrop,
                lince_content::rows::Action::Fn(Rc::new(move |w, _| close(w))),
            );
            let card = w.node(
                backdrop,
                NodeKind::Box,
                LayoutStyle::column(),
                Visual {
                    fill: look::SURFACE,
                    border: look::LINE,
                    border_colour: look::CONTROL_EDGE,
                    radius: look::TIP_RADIUS,
                    ..Visual::NONE
                },
            );
            w.semantics(
                card,
                Semantics {
                    role: Role::Dialog,
                    name: Some("Context".into()),
                    modal: true,
                    ..Default::default()
                },
            );
            w.part_key(card, "geist-authority");
            look::block_input(w, card);
            w.effect(move |w| {
                let [width, height] = w.item_size(owner);
                w.set_layout(
                    card,
                    LayoutStyle::column()
                        .fixed(width * 0.6, height * 0.6)
                        .pad_xy((width * 0.025).clamp(10., 28.), 14.)
                        .gap(10.)
                        .clip(),
                );
            });
            let head = look::row(w, card, look::COLUMN_GAP);
            title(w, head, "Context");
            let x = icon_plain(
                w,
                head,
                lince_controls::icon::Icon::Close,
                "Close context",
                close,
            );
            lince_controls::popup::escape_closes(w, card, Rc::new(close));
            w.set_focus(Some(x));
            w.effect(move |w| {
                let Some(focus) = w.focus_tracked() else {
                    return;
                };
                w.untrack(|w| {
                    if w.peek(open) == Some(true)
                        && w.rows.item.get(focus as usize) == Some(&owner)
                        && !w.focus_order_under(card).contains(&focus)
                    {
                        w.set_focus(Some(x));
                    }
                });
            });
            w.effect(move |w| {
                if w.read(snapshot).is_some() {
                    w.untrack(|w| {
                        let data = source(w, &panel, fresh);
                        inspector(w, card, data, &thread, draft.clone());
                    });
                }
            });
        });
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
        .gap(12.)
        .pad_xy(4., 8.);
    let body = w.node(slot, NodeKind::Scroll, layout, Visual::NONE);
    w.set_layout(body, layout.h(Sizing::Fill(1.)));
    let known = measured(status, thread, &counts);
    if known {
        let id = if !text(ctx, "fiote").is_empty() {
            text(ctx, "fiote")
        } else {
            text(status, "record")
        };
        let name = array(&status["fiotes"])
            .iter()
            .find(|f| text(f, "record") == id)
            .map(|f| text(f, "title"))
            .filter(|title| !title.is_empty())
            .unwrap_or("Estimated input");
        let (actual, capacity) = reported(status, thread);
        let basis = if actual.is_some() {
            "Provider report"
        } else {
            "Estimate"
        };
        let used =
            actual.unwrap_or_else(|| tokens(counts.iter().copied().fold(0, u64::saturating_add)));
        let budget = if capacity == Some(limit) { "" } else { "≈" };
        caption(
            w,
            body,
            &format!(
                "{name} · {basis} · {} of {budget}{} before draft",
                amount(used),
                amount(limit)
            ),
        );
    } else {
        caption(
            w,
            body,
            "No context estimate yet. Choose a single Fiote or wait for its first request.",
        );
    }
    if known && ctx["bytes"].is_null() && counts[0] > 0 {
        caption(
            w,
            body,
            "Preview of system instructions and draft only. The first request includes startup data and available tools.",
        );
    } else if ctx["bytes"].is_object() {
        caption(
            w,
            body,
            "The breakdown estimates the last request plus your draft. Replies and attachments can change the next request. Binary data and private provider memory are hidden.",
        );
        if array(&ctx["messages"]).is_empty() && text(ctx, "scope").contains("omitted") {
            caption(w, body, text(ctx, "scope"));
        }
    }
    if external(status, thread) {
        let state = agent_state(status, thread);
        let usage = &state["usage"];
        caption(
            w,
            body,
            "External agents manage their own memory. The breakdown estimates what Lince supplies.",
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
            if text(status, "record").is_empty() {
                caption(
                    w,
                    body,
                    "The next Fiote determines whether compaction is available.",
                );
            } else if array(&state["commands"])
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
    } else if known {
        caption(
            w,
            body,
            &format!(
                "Automatic compaction starts at about {}. The turn budget counts all requests.",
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
                w.untrack(|w| caption(w, line, &format!("≈{}", amount(tokens(size as u64)))));
            });
        } else {
            let data = data.clone();
            let thread = thread.to_owned();
            settings::parts::closed_named(
                w,
                line,
                &format!("≈{}", amount(tokens(counts[i]))),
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

    fn status(visible: Value) -> Arc<Status> {
        Arc::new(Status {
            visible,
            tokens: Default::default(),
        })
    }

    #[test]
    fn draft_uses_the_selected_fiote_and_never_the_last_settings_page() {
        let host = Rc::new(std::cell::OnceCell::new());
        let mounted = host.clone();
        let mut stage = crate::session::test_stage(
            [360., 460.],
            Rc::new(move |w, item, root| {
                let panel = Panel::new(w, item, "design", "", "");
                panel.data.replace(Some(status(json!({
                    "record":"design","intake":{"record":"root"},
                    "instructions":[{"body":"Design only"}]
                }))));
                panel.fresh.borrow_mut().automatic = true;
                let changed = w.signal(());
                mount(&panel, w, root, root, Rc::new(|_| 3), Some(changed));
                assert!(mounted.set((panel, changed)).is_ok());
            }),
        );
        let (panel, changed) = host.get().unwrap();
        let meter = stage.find(Role::Button, "Inspect context").unwrap();
        let hint = |w: &World| w.rows.handlers[&meter].tooltip.clone().unwrap();
        assert!(hint(stage.w()).starts_with("Context unavailable · draft ≈1 token"));
        stage.w().set(
            panel.dashboards,
            Some(status(json!({
                "record":"root","instructions":[{"body":"Root"}]
            }))),
        );
        stage.pump();
        let automatic = hint(stage.w());
        assert!(automatic.starts_with("Estimated context · 3 tokens of "));
        assert!(automatic.contains("<1%"));
        panel.fresh.borrow_mut().automatic = false;
        panel.fresh.borrow_mut().to = vec!["design".into()];
        stage.w().notify(changed.id);
        stage.pump();
        assert!(hint(stage.w()).starts_with("Estimated context · 5 tokens of "));
        panel.fresh.borrow_mut().to.push("root".into());
        stage.w().notify(changed.id);
        stage.pump();
        assert!(hint(stage.w()).starts_with("Context unavailable"));
        stage.click(Role::Button, "Inspect context").unwrap();
        assert!(
            stage
                .find(Role::Button, "Inspect System instructions")
                .is_none()
        );
    }

    #[test]
    fn restored_automatic_session_shows_tools_without_a_settings_record() {
        let mut stage = crate::session::test_stage(
            [520., 530.],
            Rc::new(|w, item, root| {
                let panel = Panel::new(w, item, "design", "thread", "");
                panel.data.replace(Some(status(json!({
                    "record":"", "recipients":[{"id":"automatic"}],
                    "session":{"thread":"thread", "context":{
                        "fiote":"root", "limit":8192,
                        "bytes":{"system":5,"skills":10,"tools":12,"calls":25,"results":23},
                        "messages":[{"Tool":{"text":"Project card created"}}]
                    }}
                }))));
                mount(&panel, w, root, root, Rc::new(|_| 0), None);
            }),
        );
        let meter = stage.find(Role::Button, "Inspect context").unwrap();
        let hint = stage.w().rows.handlers[&meter].tooltip.clone().unwrap();
        assert!(hint.starts_with("Estimated context · 25 tokens of ≈2730 tokens · <1%"));
        stage.click(Role::Button, "Inspect context").unwrap();
        assert!(stage.find(Role::Button, "Inspect Tool calls").is_some());
        let results = stage.find(Role::Button, "Inspect Tool results").unwrap();
        stage.w().scroll_into_view(results, 2.);
        stage.pump();
        stage.pump();
        stage.click(Role::Button, "Inspect Tool results").unwrap();
        let copy = stage.find(Role::Button, "Copy section").unwrap();
        stage.w().scroll_into_view(copy, 2.);
        stage.pump();
        stage.pump();
        let [_, y, _, height] = stage.node_rect(copy).unwrap();
        assert!(y >= 0. && y + height <= 530.);
        stage.click(Role::Button, "Close context").unwrap();
        assert!(stage.find(Role::Button, "Copy section").is_none());
    }

    #[test]
    fn the_meter_tracks_typing_and_visibly_opens_without_sending_a_message() {
        let host = Rc::new(std::cell::OnceCell::new());
        let mounted = host.clone();
        let mut stage = crate::session::test_stage(
            [420., 480.],
            Rc::new(move |w, item, root| {
                let panel = Panel::new(w, item, "design", "a", "");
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
                .contains("draft ≈1 token")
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
                .contains("draft ≈2 tokens")
        );
        stage.click(Role::Button, "Close context").unwrap();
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
    fn token_counts_follow_the_current_thread_and_skip_summary_requests() {
        let status = json!({"session":{"thread":"one"},"usage":[
            {"scope":"request","input_tokens":256,"output_tokens":17},
            {"scope":"summary","total_tokens":6800}
        ]});
        assert_eq!(reported(&status, "one"), (Some(273), None));
        assert_eq!(reported(&status, "two"), (None, None));
        assert_eq!(tokens("café".len() as u64), 2);
    }

    #[test]
    fn agent_capacity_applies_only_to_the_matching_session() {
        let status =
            json!({"agent_session":{"thread":"one","state":{"usage":{"size":65536,"used":4533}}}});
        assert_eq!(sizes(&status, "one", 0).1, 65536);
        assert_eq!(sizes(&status, "other", 0).1, 512 * 1024 / 3);
    }

    #[test]
    fn drafts_count_utf8_without_reusing_another_threads_context() {
        let s = json!({"settings":{"context_budget_bytes":8192},"session":{"thread":"a","context":{"bytes":{"system":20,"user":55,"results":100},"limit":16384}}});
        let (parts, limit) = sizes(&s, "a", "á".len());
        assert_eq!(parts.iter().sum::<u64>(), 177);
        assert_eq!(limit, 16384 / 3);
        let (parts, limit) = sizes(&s, "b", 5);
        assert_eq!(parts.iter().sum::<u64>(), 5);
        assert_eq!(limit, 8192 / 3);
    }
}
