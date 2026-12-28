use super::{Message, acp};
use nucleus::message::MessagePart;

pub(super) struct Prompt {
    pub text: String,
    pub parts: Vec<MessagePart>,
    pub supplied: Vec<Message>,
    pub notice: Option<String>,
}

fn append_text(parts: &mut Vec<MessagePart>, mut text: &str) {
    while !text.is_empty() {
        let end = text.floor_char_boundary(64 * 1024);
        parts.push(MessagePart::Text {
            text: text[..end].into(),
        });
        text = &text[end..];
    }
}

fn earlier(message: &Message) -> Vec<MessagePart> {
    let (role, text, content): (_, _, &[MessagePart]) = match message {
        Message::User(text) => ("user message", text, &[]),
        Message::Summary { text, .. } => ("thread summary", text, &[]),
        Message::RichUser { text, content } => ("user message", text, content),
        Message::Assistant { text, .. } => ("assistant reply", text, &[]),
        Message::RichAssistant { text, content } => ("assistant reply", text, content),
        Message::Tool { .. } | Message::Replay { .. } => return Vec::new(),
    };
    let mut parts = Vec::new();
    append_text(&mut parts, &format!("Earlier {role}:\n{text}"));
    parts.extend_from_slice(content);
    parts
}

fn context_cost(parts: &[MessagePart]) -> Result<(usize, usize), String> {
    let mut text = 0usize;
    let mut attachments = 0usize;
    for part in parts {
        text = text.saturating_add(match part {
            MessagePart::Text { text } => text.len(),
            MessagePart::Question { question } => question.text().len(),
            MessagePart::Steps { steps } => nucleus::operation::steps_text(steps).len(),
            MessagePart::Reference { name, uri } => name.len() + uri.len(),
            MessagePart::Attachment {
                mime_type, data, ..
            } => {
                let estimate = if mime_type.starts_with("text/") || mime_type == "application/json"
                {
                    nucleus::message::decode(data)?.len()
                } else if mime_type.starts_with("image/") {
                    4096
                } else {
                    16384
                };
                attachments = attachments.saturating_add(estimate);
                continue;
            }
        });
    }
    Ok((text, text.saturating_add(attachments)))
}

pub(super) fn prepare(
    system: &str,
    startup: &[(String, String)],
    mut history: Vec<Message>,
    body: &str,
    content: &[MessagePart],
    limit: Option<usize>,
    supported: impl Fn(&[MessagePart]) -> bool,
) -> Result<Prompt, String> {
    history.retain_mut(|message| match message {
        Message::Tool { .. } | Message::Replay { .. } => false,
        Message::Assistant { text, calls } => {
            calls.clear();
            !text.trim().is_empty()
        }
        _ => true,
    });
    let mut parts = Vec::new();
    for (label, body) in startup {
        append_text(&mut parts, &format!("{label}\n{body}"));
    }
    let prefix = parts.len();
    let text = if system.is_empty() && parts.is_empty() && history.is_empty() {
        body.to_owned()
    } else {
        append_text(&mut parts, &format!("Current user message:\n{body}"));
        system.to_owned()
    };
    parts.extend_from_slice(content);
    let (mut slots, mut wire) = acp::Connection::prompt_capacity(&text, &parts)?;
    let (required_text, estimated) = context_cost(&parts)?;
    let fixed = text.len().saturating_add(estimated);
    if text.len().saturating_add(required_text) > fiote::runtime::MAX_CONTEXT_BYTES {
        return Err("The current message and startup instructions exceed the agent text limit. Shorten them or remove an attachment.".into());
    }
    let mut budget = limit
        .unwrap_or(fiote::runtime::MAX_CONTEXT_BYTES)
        .min(fiote::runtime::MAX_CONTEXT_BYTES)
        .saturating_sub(fixed);
    let mut retained = Vec::new();
    for message in history.iter().rev() {
        if slots == 0 || budget == 0 {
            break;
        }
        let batch = earlier(message);
        if batch.len() > slots {
            break;
        }
        let encoded = nucleus::json::encoded_len(&batch).map_err(|e| e.to_string())? - 1;
        if encoded > wire {
            break;
        }
        if let Message::RichUser { content, .. } | Message::RichAssistant { content, .. } = message
            && !supported(content)
        {
            break;
        }
        let (_, cost) = context_cost(&batch)?;
        if cost > budget {
            break;
        }
        slots -= batch.len();
        wire -= encoded;
        budget -= cost;
        retained.push(batch);
    }
    let omitted = history.len() - retained.len();
    let notice = (omitted != 0).then(|| {
        let saved = if omitted == 1 { "1 earlier message remains".into() } else { format!("{omitted} earlier messages remain") };
        format!("The agent received the most recent history that fits its limits and supported formats. {saved} saved in this thread.")
    });
    let mut supplied = history.split_off(omitted);
    supplied.push(if content.is_empty() {
        Message::User(body.into())
    } else {
        Message::RichUser {
            text: body.into(),
            content: content.to_vec(),
        }
    });
    parts.splice(prefix..prefix, retained.into_iter().rev().flatten());
    Ok(Prompt {
        text,
        parts,
        supplied,
        notice,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn part(text: &str) -> MessagePart {
        MessagePart::Text { text: text.into() }
    }

    fn message(text: &str) -> Message {
        Message::User(text.into())
    }

    #[test]
    fn fresh_agent_reserves_instructions_startup_and_current_content_before_replay() {
        let history = (0..340)
            .map(|n| message(&format!("item {n}")))
            .collect::<Vec<_>>();
        let startup = [("Skill selected".into(), "Only this skill".into())];
        let current = vec![part("Attached text")];
        let prompt = prepare(
            "Ancestor\nFiote",
            &startup,
            history.clone(),
            "New question",
            &current,
            None,
            |_| true,
        )
        .unwrap();
        assert_eq!(prompt.text, "Ancestor\nFiote");
        assert_eq!(prompt.parts.len(), 256);
        assert_eq!(prompt.parts[0], part("Skill selected\nOnly this skill"));
        assert_eq!(prompt.parts[1], part("Earlier user message:\nitem 87"));
        assert_eq!(prompt.parts[253], part("Earlier user message:\nitem 339"));
        assert_eq!(
            prompt.parts[254],
            part("Current user message:\nNew question")
        );
        assert_eq!(&prompt.parts[255..], &current);
        assert_eq!(&prompt.supplied[..253], &history[87..]);
        assert!(prompt.notice.unwrap().contains("87 earlier messages"));
        assert_eq!(history[0], message("item 0"));
        let (slots, _) = acp::Connection::prompt_capacity(&prompt.text, &prompt.parts).unwrap();
        assert_eq!(slots, 0);
        let mut over = prompt.parts;
        over.push(part("one too many"));
        assert!(acp::Connection::prompt_capacity(&prompt.text, &over).is_err());
    }

    #[test]
    fn replay_preserves_a_contiguous_suffix_and_excludes_hidden_tools() {
        let prior = Message::RichUser {
            text: "Old".into(),
            content: vec![part("unsupported")],
        };
        let newest = Message::Assistant {
            text: "Recent".into(),
            calls: vec![],
        };
        let history = vec![
            message("Ancient"),
            prior,
            Message::Replay {
                provider: "other".into(),
                items: vec![],
            },
            Message::Tool {
                id: "t".into(),
                name: "lookup".into(),
                result: serde_json::json!("hidden"),
            },
            newest.clone(),
        ];
        let prompt = prepare("", &[], history, "Today", &[], None, |_| false).unwrap();
        assert!(prompt.notice.unwrap().contains("2 earlier messages"));
        assert_eq!(prompt.supplied, vec![newest, message("Today")]);
        assert_eq!(
            prompt.parts,
            vec![
                part("Earlier assistant reply:\nRecent"),
                part("Current user message:\nToday")
            ]
        );
        let bounded = prepare(
            "Pinned",
            &[],
            vec![message(&"old".repeat(2048)), message("Recent")],
            "Today",
            &[],
            Some(128),
            |_| true,
        )
        .unwrap();
        assert_eq!(bounded.supplied, vec![message("Recent"), message("Today")]);
        assert!(bounded.notice.unwrap().contains("1 earlier message"));
    }

    #[test]
    fn encoded_attachment_limit_keeps_latest_file_and_current_request() {
        let file = MessagePart::Attachment {
            name: "a.png".into(),
            mime_type: "image/png".into(),
            data: "A".repeat(4 * 1024 * 1024),
        };
        let earlier = Message::RichUser {
            text: "Old".into(),
            content: vec![file.clone()],
        };
        let prompt = prepare(
            "",
            &[],
            vec![earlier],
            "New",
            std::slice::from_ref(&file),
            None,
            |_| true,
        )
        .unwrap();
        assert_eq!(prompt.parts.last(), Some(&file));
        assert_eq!(prompt.supplied.len(), 1);
        assert!(prompt.notice.is_some());
        assert!(acp::Connection::prompt_capacity(&prompt.text, &prompt.parts).is_ok());
    }

    #[test]
    fn generated_text_parts_split_on_character_boundaries_without_truncation() {
        let body = "é".repeat(40_000);
        let prompt = prepare("Keep", &[], vec![], &body, &[], None, |_| true).unwrap();
        let mut combined = String::new();
        for part in prompt.parts {
            nucleus::message::validate(std::slice::from_ref(&part)).unwrap();
            let MessagePart::Text { text } = part else {
                panic!()
            };
            combined.push_str(&text);
        }
        assert_eq!(combined, format!("Current user message:\n{body}"));
        assert!(prompt.notice.is_none());
        let plain = prepare("", &[], vec![], "No context", &[], None, |_| true).unwrap();
        assert!(plain.parts.is_empty());
        assert_eq!(plain.text, "No context");
    }
}
