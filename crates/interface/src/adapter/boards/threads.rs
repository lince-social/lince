//! Threads and messages (Boards' round 3, B-33–B-42): a Record's threads with their privacy, a
//! thread's messages with everything a message row shows, the mention search, a message posted
//! with its mentions and content parts, a write of a message's parts, an attachment's bytes, and
//! the rule for a date written to a timestamp.
//!
//! Where the backend keeps each part of a message (read here, one query per extension for the
//! whole thread): its lifecycle (`lince.message`: author, operator, state), its content parts
//! (`lince.message-content`: `{"parts": [StoredPart]}`, attachments' bytes in
//! `lince.message-data.{part}.{chunk}`), an agent's plan (`lince.message-progress`: state and
//! steps), a tool call (`lince.tool-call`: status, preview, has_diff and the transcript's thread),
//! and, in a private conversation, its signed copy (`lince.social.message`: the author's owner)
//! and its delivery (`lince.social.delivery`: stage and error). A thread is private when the root
//! it is replicated under carries the conversation's participants (`lince.social.participants`).

use std::collections::HashMap;
use std::sync::Arc;

use nucleus::social::requests::{
    DELIVERY_NAMESPACE, MESSAGE_NAMESPACE, PARTICIPANTS_NAMESPACE, REVEAL_NAMESPACE,
};
use serde_json::{Value as J, json};

use super::{failed, run, text};
use crate::bus::RecordId;

/// Mention options a search gives (T57).
pub const MENTIONS: usize = 12;

/// The source of an attachment's bytes (B-39): `message-attachment:{message}:{part index}`.
const ATTACHMENT: &str = "message-attachment:";

/// A Record's threads, oldest first (T6): `head`, and `privacy` "private" for a private
/// conversation's thread (T80).
pub async fn threads(engine: &engine::Engine, record: &str) -> Result<Vec<J>, String> {
    let query = json!({
        "source": "record",
        "where": [{ "kind_eq": "thread" }, { "quantity_gt": "0" }, { "relation": { "kind": "feature:thread", "direction": "out", "other": record } }],
        "fields": ["uid", "head", "created_at"],
        "order": [{ "asc": "created_at" }],
    });
    let rows = run(engine, query).await?;
    let pool = &engine.store.pool;
    let mut roots: HashMap<&str, String> = HashMap::new();
    for r in &rows {
        let uid = text(r, "uid");
        if let Some(root) = store::replica::root_of(pool, uid).await.map_err(failed)? {
            roots.insert(uid, root);
        }
    }
    let root_uids: Vec<&str> = roots.values().map(String::as_str).collect();
    let private = store::records::get_extensions(pool, &root_uids, PARTICIPANTS_NAMESPACE)
        .await
        .map_err(failed)?;
    Ok(rows
        .iter()
        .map(|r| {
            let privacy = roots
                .get(text(r, "uid"))
                .filter(|root| private.contains_key(root.as_str()))
                .map(|_| "private");
            json!({ "uid": r["uid"], "head": r.get("head"), "privacy": privacy })
        })
        .collect())
}

/// The names of a private conversation's authors (T81): the local owner's own messages are "You
/// (private identity)", the peer's carry the name the peer revealed, else its alias, else
/// "Anonymous participant".
struct Private {
    local_owner: Option<String>,
    peer: String,
}

impl Private {
    async fn of(engine: &engine::Engine, thread: &str) -> Result<Option<Private>, String> {
        let pool = &engine.store.pool;
        let Some(root) = store::replica::root_of(pool, thread)
            .await
            .map_err(failed)?
        else {
            return Ok(None);
        };
        let Some(participant) = store::records::get_extension(pool, &root, PARTICIPANTS_NAMESPACE)
            .await
            .map_err(failed)?
        else {
            return Ok(None);
        };
        let reveal = store::records::get_extension(pool, &root, REVEAL_NAMESPACE)
            .await
            .map_err(failed)?;
        let named = |v: Option<&J>| {
            v.and_then(J::as_str)
                .filter(|n| !n.is_empty())
                .map(str::to_string)
        };
        let peer = named(
            reveal
                .as_ref()
                .map(|r| &r["peer"]["profile"]["fields"]["name"]),
        )
        .or_else(|| named(participant.get("alias")))
        .unwrap_or_else(|| "Anonymous participant".into());
        Ok(Some(Private {
            local_owner: participant
                .get("local_owner")
                .and_then(J::as_str)
                .map(str::to_string),
            peer,
        }))
    }

    fn name(&self, author: &str) -> String {
        if self.local_owner.as_deref() == Some(author) {
            "You (private identity)".into()
        } else {
            self.peer.clone()
        }
    }
}

/// A thread's messages, newest first (T7–T15, T73, T81, T82); Content's window takes the newest it
/// shows. Each row: `body`, `author_name`, `message_state`, and when the message has them its
/// `parts` (the stored parts as a JSON array), `plan` (`{"state","steps"}`), `tool` (`{"status",
/// "preview","has_diff"}` and the local request identity while running), `transcript` (the tool call's thread), `mentions` (the Records the body
/// links to, in order, then the parts' Record references), `delivery` and `delivery_error`.
pub async fn messages(engine: &engine::Engine, thread: &str) -> Result<Vec<J>, String> {
    let query = json!({
        "source": "record",
        "where": [{ "kind_eq": "message" }, { "quantity_gt": "0" }, { "relation": { "kind": "feature:message", "direction": "out", "other": thread } }],
        "fields": ["uid", "body", "created_at", "organ"],
        "order": [{ "desc": "created_at" }],
    });
    let rows = run(engine, query).await?;
    if rows.is_empty() {
        return Ok(rows);
    }
    let pool = &engine.store.pool;
    let uids: Vec<&str> = rows.iter().map(|r| text(r, "uid")).collect();
    let extension =
        |namespace: &'static str| store::records::get_extensions(pool, &uids, namespace);
    let lifecycle = extension("lince.message").await.map_err(failed)?;
    let content = extension("lince.message-content").await.map_err(failed)?;
    let progress = extension("lince.message-progress").await.map_err(failed)?;
    let tools = extension("lince.tool-call").await.map_err(failed)?;
    let private = Private::of(engine, thread).await?;
    let (social, delivery) = match private {
        Some(_) => (
            extension(MESSAGE_NAMESPACE).await.map_err(failed)?,
            extension(DELIVERY_NAMESPACE).await.map_err(failed)?,
        ),
        None => Default::default(),
    };
    let author = |r: &J| -> Option<String> {
        let uid = text(r, "uid");
        let own = social
            .get(uid)
            .and_then(|s| s["content"]["author_owner"].as_str());
        own.or_else(|| lifecycle.get(uid).and_then(|l| l["author"].as_str()))
            .or_else(|| r.get("organ").and_then(J::as_str))
            .map(str::to_string)
    };
    let authors: Vec<Option<String>> = rows.iter().map(author).collect();
    let names = match private {
        Some(_) => HashMap::new(),
        None => {
            let refs: Vec<&str> = authors.iter().flatten().map(String::as_str).collect();
            if refs.is_empty() {
                HashMap::new()
            } else {
                store::records::live_heads_for(pool, &refs)
                    .await
                    .map_err(failed)?
            }
        }
    };
    Ok(rows
        .iter()
        .zip(&authors)
        .map(|(r, author)| {
            let uid = text(r, "uid");
            let author_name = match (&private, author) {
                (Some(p), Some(a)) => Some(p.name(a)),
                (Some(p), None) => Some(p.peer.clone()),
                (None, Some(a)) => names.get(a).cloned(),
                (None, None) => None,
            };
            let state = match lifecycle.get(uid).and_then(|l| l["state"].as_str()) {
                Some(s @ ("writing" | "finished" | "interrupted")) => s,
                _ => "finished",
            };
            let parts = content.get(uid).map(|c| &c["parts"]).filter(|p| p.as_array().is_some_and(|a| !a.is_empty()));
            let plan = progress.get(uid).filter(|p| p["steps"].as_array().is_some_and(|s| !s.is_empty())).map(|p| json!({ "state": p["state"], "steps": p["steps"] }).to_string());
            let tool = tools.get(uid);
            let body = text(r, "body");
            let mut mentions = body_links(body);
            mentions.extend(parts.and_then(J::as_array).into_iter().flatten().filter(|p| p["kind"] == "reference").filter_map(|p| p["uri"].as_str()?.strip_prefix("record:")).map(str::to_string));
            let delivered = delivery.get(uid);
            json!({
                "uid": uid, "body": body, "author_name": author_name, "message_state": state,
                "created_at": text(r, "created_at"),
                "parts": parts.map(J::to_string), "plan": plan,
                "tool": tool.map(|t| {
                    let mut step = json!({ "status": t["status"], "preview": t["preview"], "has_diff": t["has_diff"] });
                    if private.is_none() && t["status"] == "completed"
                        && let Some(reply) = t["workspace_reply"].as_str()
                    {
                        step["workspace_reply"] = reply.into();
                        step["on_canvas"] = t["on_canvas"].clone();
                        if t["workspace_retries"].is_array() {
                            step["workspace_retries"] = t["workspace_retries"].clone();
                        }
                    }
                    if private.is_none() && t["status"] == "failed"
                        && t["has_diff"] != true && t["workspace_recheck"] == uid
                    {
                        step["workspace_recheck"] = uid.into();
                    }
                    // Match the local approval by both IDs, never by a display
                    // name or by the tool transcript's separate thread.
                    if private.is_none() && t["status"] == "in_progress"
                        && let Some(author) = author
                    {
                        step["conversation"] = thread.into();
                        step["speaker"] = author.as_str().into();
                    }
                    step.to_string()
                }),
                "transcript": tool.and_then(|t| t["thread"].as_str()).map(|t| json!([t])),
                "mentions": (!mentions.is_empty()).then(|| json!(mentions)),
                "delivery": delivered.and_then(|d| d["stage"].as_str()).map(delivery_label),
                "delivery_error": delivered.and_then(|d| d["error"].as_str()),
            })
        })
        .collect())
}

/// The uids of a body's Record links (`[label](record:uid)`), in the order and with the same rule
/// as `lince_boards::threads::mentions::linked_labels`, so a row pairs each label with its
/// Record (B-36).
pub fn body_links(body: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = body;
    while let Some(i) = rest.find("](record:") {
        let chars: Vec<char> = rest[..i].chars().collect();
        let (mut depth, mut k, mut opened) = (0usize, chars.len(), false);
        while k > 0 {
            k -= 1;
            let escaped = k > 0 && chars[k - 1] == '\\';
            match chars[k] {
                ']' if !escaped => depth += 1,
                '[' if !escaped => {
                    if depth == 0 {
                        opened = true;
                        break;
                    }
                    depth -= 1;
                }
                _ => {}
            }
        }
        let after = &rest[i + 9..];
        if opened {
            let end = after.find(')').unwrap_or(after.len());
            out.push(after[..end].trim().to_string());
        }
        rest = after;
    }
    out
}

/// A private message's delivery stage as the message says it (T82).
pub fn delivery_label(stage: &str) -> String {
    match stage {
        "recipient-durable" => "The recipient saved this Message",
        "recipient-refused" => "The recipient declined this Message",
        "mailbox-stored" => {
            "Mailbox storage was confirmed. The recipient has not confirmed receipt"
        }
        "queued" | "waiting" => "Saved on this device; waiting for keys or mailbox delivery",
        "held" => "Delivery paused; review current device keys and permissions",
        "expired" => "Delivery time ended; the retained Message is still available",
        "cancelled" => "Delivery stopped; the retained Message is still available",
        other => other,
    }
    .to_string()
}

/// At most [`MENTIONS`] Records to mention for `text` (T57): those whose short name, title or uid
/// contains it (case ignored); the exact short name first, then short names starting with it, then
/// by title and uid. Empty text puts Records without a short name first, as the product does.
pub async fn mention_candidates(engine: &engine::Engine, text: &str) -> Result<Vec<J>, String> {
    let rows = run(
        engine,
        json!({ "source": "record", "fields": ["uid", "slug", "head"] }),
    )
    .await?;
    Ok(ranked_mentions(&rows, text))
}

/// The ranking of [`mention_candidates`], on rows with `uid`, `slug` and `head`.
pub fn ranked_mentions(rows: &[J], text: &str) -> Vec<J> {
    let needle = text.to_lowercase();
    let mut found: Vec<(String, String, String, &J)> =
        rows.iter()
            .filter_map(|r| {
                let (uid, slug, head) = (
                    super::text(r, "uid").to_lowercase(),
                    super::text(r, "slug").to_lowercase(),
                    super::text(r, "head").to_lowercase(),
                );
                (slug.contains(&needle) || head.contains(&needle) || uid.contains(&needle))
                    .then_some((slug, head, super::text(r, "uid").to_string(), r))
            })
            .collect();
    found.sort_by(|a, b| {
        (a.0 != needle, !a.0.starts_with(&needle), &a.1, &a.2).cmp(&(
            b.0 != needle,
            !b.0.starts_with(&needle),
            &b.1,
            &b.2,
        ))
    });
    found.truncate(MENTIONS);
    found
        .into_iter()
        .map(|(_, _, uid, r)| json!({ "uid": uid, "slug": r.get("slug"), "head": r.get("head") }))
        .collect()
}

/// A posted message's body (T62): each taken mention, a byte range of `body` and its Record,
/// written as `[text](record:uid)` (`threads::mentions::encode`); a Record without a uid here stays
/// plain text.
pub fn post_body(
    body: &str,
    mentions: &[(u32, u32, RecordId)],
    uid: impl Fn(RecordId) -> Option<String>,
) -> String {
    use lince_boards::threads::mentions::{Link, encode};
    let links: Vec<Link> = mentions
        .iter()
        .map(|&(start, end, record)| Link {
            range: start as usize..end as usize,
            record,
        })
        .collect();
    encode(body, &links, uid)
}

/// A posted message's content parts, as the composer sends them (the backend's `MessagePart`
/// JSON); the backend validates their limits.
pub fn message_parts(parts: Vec<J>) -> Result<Vec<nucleus::message::MessagePart>, String> {
    parts
        .into_iter()
        .map(|p| {
            serde_json::from_value(p)
                .map_err(|e| format!("The message's contents could not be read: {e}"))
        })
        .collect()
}

/// The content extension a write of a message's `parts` field sets (B-37): the field holds the
/// stored parts as a JSON array (or the extension's own `{"parts": [...]}`).
pub fn content_extension(field: &str) -> Result<J, String> {
    let v: J = serde_json::from_str(field)
        .map_err(|e| format!("The message's contents could not be read: {e}"))?;
    match v {
        J::Array(_) => Ok(json!({ "parts": v })),
        J::Object(ref o) if o.get("parts").is_some_and(J::is_array) => Ok(v),
        _ => Err("The message's contents could not be read".into()),
    }
}

/// The message and part index an attachment fetch names (B-39), from
/// `message-attachment:{message}:{index}`.
pub fn attachment_source(source: &str) -> Option<(RecordId, usize)> {
    let (message, index) = source.strip_prefix(ATTACHMENT)?.split_once(':')?;
    Some((message.parse().ok()?, index.parse().ok()?))
}

/// The bytes of attachment `index` of `message` (the engine's `ReadMessageAttachment`), at most
/// `max_bytes`.
pub async fn attachment_bytes(
    engine: &engine::Engine,
    message: String,
    index: usize,
    max_bytes: u64,
) -> Result<Arc<[u8]>, Arc<str>> {
    let outcome = engine
        .act(
            engine::actions::Action::ReadMessageAttachment { message, index },
            None,
        )
        .await
        .map_err(|e| Arc::<str>::from(e.to_string()))?;
    let data = outcome
        .data
        .as_ref()
        .and_then(|d| d.get("data"))
        .and_then(J::as_str)
        .ok_or_else(|| Arc::<str>::from("The attachment is unavailable or still syncing."))?;
    let bytes = nucleus::message::decode(data).map_err(Arc::<str>::from)?;
    if bytes.len() as u64 > max_bytes {
        return Err(Arc::from("The attachment is larger than this view reads."));
    }
    Ok(Arc::from(bytes))
}

/// A date written to a field that holds a timestamp keeps its time of day and offset on the new
/// day (B-52, C65): Content sees a timestamp as its date part, so the new day replaces that part.
/// A plain date, or nothing, becomes the new date.
pub fn keep_time(old: Option<&str>, new_date: &str) -> String {
    match old {
        Some(old)
            if old.len() > 10
                && old.is_char_boundary(10)
                && super::super::rows::days(old).is_some()
                && matches!(old.as_bytes()[10], b'T' | b't' | b' ') =>
        {
            format!("{new_date}{}", &old[10..])
        }
        _ => new_date.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn body_links_follow_the_labels_order_and_rule() {
        let body = r"Hello [@a\_b\*c](record:r_4) and [@bo](record:r_5)! see [the \[x\]](record:r_1) and [web](https://x)";
        assert_eq!(body_links(body), ["r_4", "r_5", "r_1"]);
        let labels = lince_boards::threads::mentions::linked_labels(body);
        assert_eq!(labels.len(), body_links(body).len(), "one uid per label");
        assert!(body_links("no [links](https://x) here").is_empty());
        assert_eq!(
            body_links("[a](record:r_1) [a](record:r_1)"),
            ["r_1", "r_1"],
            "a repeat keeps its place"
        );
    }

    #[test]
    fn mentions_rank_the_exact_short_name_then_prefixes_then_titles() {
        let rows: Vec<J> = [("r_1", "ana", "Ana Lima"), ("r_2", "anabel", "Anabel"), ("r_3", "", "Banana bread"), ("r_4", "x", "Juliana"), ("r_5", "zeta", "Zeta")]
            .iter()
            .map(|(u, s, h)| json!({ "uid": u, "slug": if s.is_empty() { J::Null } else { json!(s) }, "head": h }))
            .collect();
        let uids = |v: Vec<J>| {
            v.iter()
                .map(|r| text(r, "uid").to_string())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            uids(ranked_mentions(&rows, "ANA")),
            ["r_1", "r_2", "r_3", "r_4"],
            "exact, prefix, then by title"
        );
        assert_eq!(
            uids(ranked_mentions(&rows, ""))[0],
            "r_3",
            "empty text: no short name first"
        );
        assert_eq!(uids(ranked_mentions(&rows, "r_5")), ["r_5"], "by uid");
        let many: Vec<J> = (0..30)
            .map(|i| json!({ "uid": format!("r_{i}"), "slug": format!("s{i}"), "head": "h" }))
            .collect();
        assert_eq!(ranked_mentions(&many, "s").len(), MENTIONS);
    }

    #[test]
    fn a_posted_body_links_its_mentions_and_parts_are_the_backends() {
        let body = post_body("Hi @ana and @x", &[(3, 7, 9), (12, 14, 10)], |r| {
            (r == 9).then(|| "r_ana".to_string())
        });
        assert_eq!(
            body, "Hi [@ana](record:r_ana) and @x",
            "a Record without a uid stays plain"
        );
        let parts = message_parts(vec![
            json!({ "kind": "text", "text": "x" }),
            json!({ "kind": "reference", "name": "Plan", "uri": "record:r_1" }),
            json!({ "kind": "attachment", "name": "a.txt", "mime_type": "text/plain", "data": "YQ==" }),
            json!({ "kind": "steps", "steps": [{ "content": "Draft", "status": "pending", "priority": "medium" }] }),
        ])
        .expect("the composer's parts are the backend's");
        assert_eq!(parts.len(), 4);
        assert!(message_parts(vec![json!({ "kind": "video" })]).is_err());
    }

    #[test]
    fn a_parts_write_is_the_content_extension() {
        assert_eq!(
            content_extension(r#"[{"kind":"text","text":"x"}]"#).unwrap(),
            json!({ "parts": [{ "kind": "text", "text": "x" }] })
        );
        assert_eq!(
            content_extension(r#"{"parts":[]}"#).unwrap(),
            json!({ "parts": [] })
        );
        assert!(content_extension("{}").is_err() && content_extension("x").is_err());
    }

    #[test]
    fn attachment_sources_name_a_message_and_a_part() {
        assert_eq!(attachment_source("message-attachment:42:3"), Some((42, 3)));
        assert_eq!(attachment_source("message-attachment:42"), None);
        assert_eq!(attachment_source("files/a.png"), None);
    }

    #[test]
    fn a_date_keeps_a_timestamps_time_and_offset() {
        assert_eq!(
            keep_time(Some("2026-11-24T10:30:00-03:00"), "2026-11-27"),
            "2026-11-27T10:30:00-03:00"
        );
        assert_eq!(
            keep_time(Some("2026-11-24T23:59:59.250Z"), "2027-01-02"),
            "2027-01-02T23:59:59.250Z"
        );
        assert_eq!(
            keep_time(Some("2026-11-24"), "2026-11-27"),
            "2026-11-27",
            "a date stays a date"
        );
        assert_eq!(keep_time(None, "2026-11-27"), "2026-11-27");
        assert_eq!(keep_time(Some("soon"), "2026-11-27"), "2026-11-27");
    }

    #[test]
    fn delivery_stages_read_as_the_product_says_them() {
        assert_eq!(
            delivery_label("recipient-durable"),
            "The recipient saved this Message"
        );
        assert_eq!(
            delivery_label("waiting"),
            "Saved on this device; waiting for keys or mailbox delivery"
        );
        assert_eq!(delivery_label("new-stage"), "new-stage");
    }
}
