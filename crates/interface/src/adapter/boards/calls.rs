use serde_json::{Value as J, json};

use super::failed;

const HISTORY: usize = 50;
const DEVICE: &str = "lince-interface";
const PERSON: &str = "call-person:";
const MEMBER: &str = "call-member:";

fn person_row(root: &str, person: &str) -> String {
    format!("{PERSON}{root}:{person}")
}

fn member_row(root: &str, organ: &str) -> String {
    format!("{MEMBER}{root}:{organ}")
}

pub fn person_of(uid: &str) -> Option<(&str, &str)> {
    uid.strip_prefix(PERSON)?.split_once(':')
}

pub fn member_of(uid: &str) -> Option<(&str, &str)> {
    uid.strip_prefix(MEMBER)?.split_once(':')
}

pub async fn calls(engine: &engine::Engine, thread: &str) -> Result<Vec<J>, String> {
    let mut rows = Vec::new();
    if let Ok(live) = engine
        .call_for_session(
            thread.to_string(),
            None,
            None,
            DEVICE,
            engine::calls::Operation::Inspect,
        )
        .await
        && let Some(call) = &live.call
    {
        for p in &live.participants {
            let id = &p.identity;
            rows.push(json!({ "uid": format!("call:{call}:{}:{}:{}", id.organ, id.person, id.device), "kind": "live", "name": p.name, "source": p.organ_name }));
        }
    }
    let pool = &engine.store.pool;
    let private = match store::replica::root_of(pool, thread)
        .await
        .map_err(failed)?
    {
        Some(root) => store::records::get_extension(
            pool,
            &root,
            nucleus::social::requests::PARTICIPANTS_NAMESPACE,
        )
        .await
        .map_err(failed)?
        .is_some(),
        None => false,
    };
    if private {
        return Ok(rows);
    }
    let Some(call) = store::vocabulary::feature_read(pool, "call")
        .await
        .map_err(failed)?
    else {
        return Ok(rows);
    };
    let mut finished: Vec<(String, J)> = store::assertions::subjects_pointing_to(pool, &call, thread)
        .await
        .map_err(failed)?
        .into_iter()
        .filter(|r| r.kind == "call_session")
        .filter_map(|r| {
            let body: J = serde_json::from_str(&r.body).ok()?;
            let started = body["started_at"].as_str().unwrap_or(&r.created_at).to_string();
            Some((started.clone(), json!({ "uid": r.uid, "kind": "finished", "name": body["started_by"], "created_at": started, "amount": body["duration_seconds"] })))
        })
        .collect();
    finished.sort_by(|a, b| b.0.cmp(&a.0));
    rows.extend(finished.into_iter().take(HISTORY).map(|(_, row)| row));
    Ok(rows)
}

pub async fn membership(engine: &engine::Engine, thread: &str) -> Result<Vec<J>, String> {
    let context = engine.call_context(thread, None).await.map_err(failed)?;
    let root = &context.root;
    let mut rows: Vec<J> = context
        .people
        .iter()
        .map(|(person, name)| json!({ "uid": person_row(root, person), "kind": "person", "name": name, "personal": context.admitted.contains(person) }))
        .collect();
    if let Some(group) = &context.group {
        rows.extend(group.membership.members.iter().map(|m| {
            let state = if m.removed {
                "removed"
            } else if m.accepted {
                "accepted"
            } else {
                "invited"
            };
            json!({ "uid": member_row(root, &m.organ), "kind": "member", "name": m.name, "visibility": state })
        }));
    }
    rows.extend(context.organs.iter().map(|(organ, name)| json!({ "uid": organ, "kind": "organ", "name": name, "preferred": context.current_organs.contains(organ) })));
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn membership_rows_carry_their_group_and_who() {
        assert_eq!(
            person_of(&person_row("r_root", "r_ana")),
            Some(("r_root", "r_ana"))
        );
        assert_eq!(
            member_of(&member_row("r_root", "r_home")),
            Some(("r_root", "r_home"))
        );
        assert_eq!(
            person_of(&member_row("r_root", "r_home")),
            None,
            "a member row is not a Person row"
        );
        assert_eq!(member_of("r_home"), None);
    }
}
