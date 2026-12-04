//! A message's content parts (T15, T46–T53, T66–T72): what it carries beside its body, as the
//! backend keeps it (`nucleus::message`): text, references, attachments, step lists and
//! questions, at most 16 per message and 4 MiB in all.
//!
//! **Two forms.** The composer holds parts with their bytes and sends them as the backend's
//! `MessagePart` JSON (an attachment's bytes in Base64, [`Part::sent`]). A stored message's row
//! carries its parts as the backend stores them (`StoredPart`: an attachment by its size, digest
//! and chunk count) in its `parts` field, a JSON array ([`parse_stored`]). Answering a question or
//! changing a step's status writes that field whole (`World::mutate`): shown at once, reverted
//! with its reason on refusal (T67, T69 changed); the Program's adapter maps the write to the
//! message's content extension.

use serde_json::{Value, json};
use std::sync::Arc;

/// Parts in one message (T52).
pub const MAX_PARTS: usize = 16;
/// Content of one message, attachments counted decoded (T47, T52).
pub const MAX_BYTES: usize = 4 * 1024 * 1024;
/// Bytes in one text part (T52).
pub const MAX_TEXT_PART: usize = 64 * 1024;
/// Steps in a step list, and bytes in one step (T66).
pub const MAX_STEPS: usize = 64;
pub const MAX_STEP_BYTES: usize = 2048;
/// Characters in the step list field (T66).
pub const STEP_FIELD_MAX: usize = 8192;
/// Bytes of a reference's name taken from what was typed (T51).
pub const REFERENCE_NAME: usize = 512;

/// A step's state (T67).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StepState {
    Pending,
    InProgress,
    Completed,
}

impl StepState {
    pub fn key(self) -> &'static str {
        match self {
            StepState::Pending => "pending",
            StepState::InProgress => "in_progress",
            StepState::Completed => "completed",
        }
    }

    /// How a step list row names it (T67).
    pub fn label(self) -> &'static str {
        match self {
            StepState::Pending => "Pending",
            StepState::InProgress => "InProgress",
            StepState::Completed => "Completed",
        }
    }

    fn from_key(s: &str) -> Option<StepState> {
        Some(match s {
            "pending" => StepState::Pending,
            "in_progress" => StepState::InProgress,
            "completed" => StepState::Completed,
            _ => return None,
        })
    }

    /// "Change status" cycles Pending → InProgress → Completed → Pending (T67).
    pub fn next(self) -> StepState {
        match self {
            StepState::Pending => StepState::InProgress,
            StepState::InProgress => StepState::Completed,
            StepState::Completed => StepState::Pending,
        }
    }
}

/// One step of a step list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Step {
    pub content: Arc<str>,
    pub state: StepState,
    /// "low", "medium" or "high".
    pub priority: Arc<str>,
}

/// One content part.
#[derive(Clone, Debug, PartialEq)]
pub enum Part {
    Text(Arc<str>),
    Reference {
        name: Arc<str>,
        uri: Arc<str>,
    },
    /// An attachment: in the composer with its bytes; in a stored message with its size only.
    Attachment {
        name: Arc<str>,
        media_type: Arc<str>,
        size: usize,
        bytes: Option<Arc<[u8]>>,
    },
    Steps(Vec<Step>),
    /// A question (`nucleus::question::Question`): kept as its JSON object, its form a JSON
    /// Schema the shared question form reads.
    Question(Value),
}

/// The media type of a file name, from its extension (T48).
pub fn media_type(name: &str) -> &'static str {
    let ext = name
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "wav" => "audio/wav",
        "mp3" => "audio/mpeg",
        "ogg" => "audio/ogg",
        "flac" => "audio/flac",
        "m4a" => "audio/mp4",
        "mp4" | "m4v" => "video/mp4",
        "webm" => "video/webm",
        "mov" => "video/quicktime",
        "pdf" => "application/pdf",
        "csv" => "text/csv",
        "json" => "application/json",
        "txt" | "md" | "rs" | "py" | "js" | "ts" | "toml" | "yaml" | "yml" => "text/plain",
        _ => "application/octet-stream",
    }
}

/// Whether an attachment's media type can be converted to text (T53).
pub fn is_text(media_type: &str) -> bool {
    media_type.starts_with("text/") || media_type == "application/json"
}

/// Standard Base64 with padding.
pub fn base64(bytes: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for c in bytes.chunks(3) {
        let n = (u32::from(c[0]) << 16)
            | (u32::from(*c.get(1).unwrap_or(&0)) << 8)
            | u32::from(*c.get(2).unwrap_or(&0));
        out.push(A[(n >> 18) as usize & 63] as char);
        out.push(A[(n >> 12) as usize & 63] as char);
        out.push(if c.len() > 1 {
            A[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if c.len() > 2 {
            A[n as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

impl Part {
    /// The part as the backend's `MessagePart` JSON, to send.
    pub fn sent(&self) -> Value {
        match self {
            Part::Text(t) => json!({ "kind": "text", "text": &**t }),
            Part::Reference { name, uri } => {
                json!({ "kind": "reference", "name": &**name, "uri": &**uri })
            }
            Part::Attachment {
                name,
                media_type,
                bytes,
                ..
            } => {
                json!({ "kind": "attachment", "name": &**name, "mime_type": &**media_type, "data": base64(bytes.as_deref().unwrap_or(&[])) })
            }
            Part::Steps(steps) => {
                json!({ "kind": "steps", "steps": steps.iter().map(step_json).collect::<Vec<_>>() })
            }
            Part::Question(q) => json!({ "kind": "question", "question": q }),
        }
    }

    /// Decoded bytes this part adds to a message.
    pub fn bytes(&self) -> usize {
        match self {
            Part::Text(t) => t.len(),
            Part::Reference { name, uri } => name.len() + uri.len(),
            Part::Attachment { size, .. } => *size,
            Part::Steps(s) => s.iter().map(|x| x.content.len()).sum(),
            Part::Question(q) => q.to_string().len(),
        }
    }

    /// How the composer lists an attached item (T53).
    pub fn item_label(&self) -> String {
        match self {
            Part::Text(t) => t.to_string(),
            Part::Reference { name, uri } => format!("{name} · reference: {uri}"),
            Part::Attachment {
                name,
                media_type,
                size,
                ..
            } => format!("{name} · {media_type} · {size} bytes"),
            Part::Steps(s) => s
                .iter()
                .map(|x| x.content.as_ref())
                .collect::<Vec<_>>()
                .join("\n"),
            Part::Question(q) => format!(
                "Question for {}: {}",
                q["responder"].as_str().unwrap_or(""),
                q["prompt"].as_str().unwrap_or("")
            ),
        }
    }
}

fn step_json(s: &Step) -> Value {
    json!({ "content": &*s.content, "status": s.state.key(), "priority": &*s.priority })
}

/// A step list from the field's text (T66): each non-blank line a pending, medium step; 1–64
/// steps of at most 2,048 bytes.
pub fn steps_from(text: &str) -> Result<Vec<Step>, &'static str> {
    let steps: Vec<Step> = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(|l| Step {
            content: Arc::from(l),
            state: StepState::Pending,
            priority: Arc::from("medium"),
        })
        .collect();
    if steps.is_empty()
        || steps.len() > MAX_STEPS
        || steps.iter().any(|s| s.content.len() > MAX_STEP_BYTES)
    {
        return Err("Use 1–64 steps, each with 1–2048 bytes of text.");
    }
    Ok(steps)
}

/// A reference from what was typed in "Resource URL or Record UID" (T51): a Record id becomes
/// `record:<id>`; the name is the first 512 characters.
pub fn reference_from(typed: &str) -> Result<Part, &'static str> {
    let t = typed.trim();
    if t.is_empty() {
        return Err("Use a named Record, file, or HTTP resource reference.");
    }
    let lower = t.to_ascii_lowercase();
    let uri = if lower.starts_with("http://")
        || lower.starts_with("https://")
        || lower.starts_with("record:")
        || lower.starts_with("file:")
    {
        t.to_string()
    } else if !t.contains(char::is_whitespace) && !t.contains('/') && !t.contains(':') {
        format!("record:{t}")
    } else {
        return Err("Use a named Record, file, or HTTP resource reference.");
    };
    let name: String = t.chars().take(REFERENCE_NAME).collect();
    Ok(Part::Reference {
        name: Arc::from(name),
        uri: Arc::from(uri),
    })
}

/// A file name the backend accepts (T52): no directory, no control characters.
pub fn valid_file_name(name: &str) -> bool {
    !name.is_empty()
        && !name.contains(['/', '\\'])
        && !name.chars().any(char::is_control)
        && name != "."
        && name != ".."
}

/// Checks a message's parts before sending (T52), with the backend's wording.
pub fn check(parts: &[Part]) -> Result<(), &'static str> {
    if parts.len() > MAX_PARTS {
        return Err("Use at most 16 content parts per message.");
    }
    let mut total = 0usize;
    let mut attached = 0usize;
    for p in parts {
        match p {
            Part::Text(t) if t.len() > MAX_TEXT_PART => return Err("A text part exceeds 64 KiB."),
            Part::Attachment { name, size, .. } => {
                if !valid_file_name(name) {
                    return Err("Choose a filename without a directory or control characters.");
                }
                attached += size;
            }
            _ => {}
        }
        total += p.bytes();
    }
    if attached > MAX_BYTES {
        return Err("Attachments exceed the 4 MiB message limit.");
    }
    if total > MAX_BYTES {
        return Err("Message contents exceed 4 MiB.");
    }
    Ok(())
}

/// A stored message's parts, from its `parts` field (a JSON array of `StoredPart`s); `None` when
/// it cannot be read (T15: "Message contents are unavailable or use an unsupported format.").
pub fn parse_stored(field: &str) -> Option<Vec<Part>> {
    if field.trim().is_empty() {
        return Some(Vec::new());
    }
    let v: Value = serde_json::from_str(field).ok()?;
    let arr = v
        .as_array()
        .or_else(|| v.get("parts").and_then(Value::as_array))?;
    arr.iter().take(MAX_PARTS).map(stored_part).collect()
}

fn stored_part(v: &Value) -> Option<Part> {
    let s = |k: &str| v.get(k).and_then(Value::as_str).map(Arc::from);
    Some(match v.get("kind")?.as_str()? {
        "text" => Part::Text(s("text")?),
        "reference" => Part::Reference {
            name: s("name")?,
            uri: s("uri")?,
        },
        "attachment" => Part::Attachment {
            name: s("name")?,
            media_type: s("mime_type")?,
            size: v.get("bytes").and_then(Value::as_u64).unwrap_or(0) as usize,
            bytes: None,
        },
        "steps" => Part::Steps(
            v.get("steps")?
                .as_array()?
                .iter()
                .map(|x| {
                    Some(Step {
                        content: Arc::from(x.get("content")?.as_str()?),
                        state: StepState::from_key(x.get("status")?.as_str()?)?,
                        priority: Arc::from(
                            x.get("priority")
                                .and_then(Value::as_str)
                                .unwrap_or("medium"),
                        ),
                    })
                })
                .collect::<Option<Vec<_>>>()?,
        ),
        "question" => Part::Question(v.get("question")?.clone()),
        _ => return None,
    })
}

/// The `parts` field with step `step` of part `part` set to `state` (T67), or `None` when that
/// part is no longer a step list.
pub fn with_step_state(field: &str, part: usize, step: usize, state: StepState) -> Option<String> {
    let mut v: Value = serde_json::from_str(field).ok()?;
    let arr = if v.is_array() {
        &mut v
    } else {
        v.get_mut("parts")?
    };
    let s = arr.get_mut(part)?.get_mut("steps")?.get_mut(step)?;
    s.as_object_mut()?
        .insert("status".into(), json!(state.key()));
    Some(v.to_string())
}

/// The `parts` field with question `part` answered, declined or cancelled (T69): `state` is
/// "answered" (with `answers`), "declined" or "cancelled".
pub fn with_question_state(
    field: &str,
    part: usize,
    state: &str,
    answers: Option<Value>,
) -> Option<String> {
    let mut v: Value = serde_json::from_str(field).ok()?;
    let arr = if v.is_array() {
        &mut v
    } else {
        v.get_mut("parts")?
    };
    let q = arr.get_mut(part)?.get_mut("question")?.as_object_mut()?;
    q.insert("state".into(), json!(state));
    q.insert("answers".into(), answers.unwrap_or(Value::Null));
    Some(v.to_string())
}

/// A new question for the draft (T68): a prompt, who answers ("me" means yourself) and the
/// form's fields; `fields` are (label, type, choices, required), the type one of "Text",
/// "Number", "Yes / no", "One choice", "Several choices".
pub fn question(
    prompt: &str,
    responder: &str,
    fields: &[(String, String, Vec<String>, bool)],
) -> Result<Part, &'static str> {
    if prompt.trim().is_empty() || responder.trim().is_empty() || responder.len() > 256 {
        return Err("A question needs a prompt and one intended responder.");
    }
    let mut properties = serde_json::Map::new();
    let mut required = Vec::new();
    for (i, (label, kind, choices, req)) in fields.iter().enumerate() {
        let key = format!("field_{}", i + 1);
        let title = if label.trim().is_empty() {
            format!("Field {}", i + 1)
        } else {
            label.trim().to_string()
        };
        let schema = match kind.as_str() {
            "Number" => json!({ "type": "number", "title": title }),
            "Yes / no" => json!({ "type": "boolean", "title": title }),
            "One choice" => json!({ "type": "string", "title": title, "enum": choices }),
            "Several choices" => {
                json!({ "type": "array", "title": title, "items": { "type": "string", "enum": choices }, "uniqueItems": true })
            }
            _ => json!({ "type": "string", "title": title }),
        };
        if *req {
            required.push(Value::from(key.clone()));
        }
        properties.insert(key, schema);
    }
    let schema = json!({ "type": "object", "properties": properties, "required": required });
    Ok(Part::Question(
        json!({ "prompt": prompt.trim(), "responder": responder.trim(), "schema": schema, "state": "pending", "answers": null, "expires_ms": null }),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_matches_the_standard_alphabet_and_padding() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
        assert_eq!(base64(&[0xff, 0xfe]), "//4=");
    }

    #[test]
    fn media_types_follow_the_extension() {
        assert_eq!(media_type("Photo.JPG"), "image/jpeg");
        assert_eq!(media_type("notes.md"), "text/plain");
        assert_eq!(media_type("data.json"), "application/json");
        assert_eq!(media_type("archive"), "application/octet-stream");
        assert!(is_text("text/plain") && is_text("application/json") && !is_text("image/png"));
    }

    #[test]
    fn steps_references_and_limits_use_the_products_words() {
        let s = steps_from("Draft\n\n  Review  \n").unwrap();
        assert_eq!(
            s.iter().map(|x| &*x.content).collect::<Vec<_>>(),
            ["Draft", "Review"]
        );
        assert_eq!(s[0].state, StepState::Pending);
        assert!(steps_from(" \n ").is_err());
        assert_eq!(
            reference_from("r_abc").unwrap(),
            Part::Reference {
                name: "r_abc".into(),
                uri: "record:r_abc".into()
            }
        );
        assert!(
            matches!(reference_from("https://example.org/a").unwrap(), Part::Reference { uri, .. } if &*uri == "https://example.org/a")
        );
        assert!(reference_from("two words").is_err());
        let big = Part::Attachment {
            name: "a.bin".into(),
            media_type: "application/octet-stream".into(),
            size: MAX_BYTES + 1,
            bytes: None,
        };
        assert_eq!(
            check(&[big]),
            Err("Attachments exceed the 4 MiB message limit.")
        );
        let bad = Part::Attachment {
            name: "../a".into(),
            media_type: "text/plain".into(),
            size: 1,
            bytes: None,
        };
        assert_eq!(
            check(&[bad]),
            Err("Choose a filename without a directory or control characters.")
        );
        assert_eq!(
            check(&vec![Part::Text("x".into()); 17]),
            Err("Use at most 16 content parts per message.")
        );
    }

    #[test]
    fn stored_parts_read_back_and_step_and_question_changes_write_the_field() {
        let field = r#"[{"kind":"text","text":"Hi"},{"kind":"reference","name":"Plan","uri":"record:r_1"},{"kind":"attachment","name":"a.png","mime_type":"image/png","bytes":12,"sha256":"00","chunks":1},{"kind":"steps","steps":[{"content":"Draft","status":"pending","priority":"medium"}]},{"kind":"question","question":{"prompt":"Size?","responder":"r_p","schema":{"type":"object","properties":{}},"state":"pending","answers":null,"expires_ms":null}}]"#;
        let parts = parse_stored(field).unwrap();
        assert_eq!(parts.len(), 5);
        assert!(matches!(
            &parts[2],
            Part::Attachment {
                size: 12,
                bytes: None,
                ..
            }
        ));
        let changed = with_step_state(field, 3, 0, StepState::InProgress).unwrap();
        assert!(
            matches!(&parse_stored(&changed).unwrap()[3], Part::Steps(s) if s[0].state == StepState::InProgress)
        );
        let answered = with_question_state(field, 4, "declined", None).unwrap();
        assert!(
            matches!(&parse_stored(&answered).unwrap()[4], Part::Question(q) if q["state"] == "declined")
        );
        assert_eq!(parse_stored("not json"), None);
        assert_eq!(
            parse_stored(r#"[{"kind":"video"}]"#),
            None,
            "an unknown kind is unreadable"
        );
        assert_eq!(parse_stored(""), Some(Vec::new()));
    }

    #[test]
    fn a_question_needs_a_prompt_and_a_responder_and_builds_a_form() {
        assert!(question(" ", "me", &[]).is_err());
        let q = question(
            "Which size?",
            "me",
            &[(
                "Size".into(),
                "One choice".into(),
                vec!["S".into(), "M".into()],
                true,
            )],
        )
        .unwrap();
        let Part::Question(v) = q else {
            panic!("a question")
        };
        assert_eq!(v["responder"], "me");
        assert_eq!(
            v["schema"]["properties"]["field_1"]["enum"],
            json!(["S", "M"])
        );
        assert_eq!(v["schema"]["required"], json!(["field_1"]));
        assert!(
            lince_controls::question::Schema::parse(&v["schema"].to_string()).is_ok(),
            "the shared form reads it"
        );
    }
}
