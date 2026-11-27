//! The Records with a shader effect (F5; the Program's P-73, `main`'s one-off in the adapter): a
//! result the adapter computes, every live Record with a `lince.wgsl` extension
//! (`nucleus::shader_effect::Extension`) as a row with its `uid`, `extension` (the extension's
//! JSON text) and `quantity` (an effect's rules choose its program by it).
//!
//! - **Computed** on the Cell's runtime like Boards' results and fed through the same
//!   `nucleus::rows::Feed`: one read of the extension table by namespace (an index range,
//!   `record_extension_namespace`: as many rows as there are effects, never a scan of every
//!   Record), then the quantities of those Records in one query.
//! - **Again only when a fact batch can change it** (the dependency index's rule, D4): a batch that
//!   sets, changes or clears a `lince.wgsl` extension (its fact's payload names the namespace), or
//!   that changes the quantity of or deletes a Record already in the result. Any other batch costs
//!   a look at its facts and nothing more; a refresh (missed facts) computes it again.

use std::collections::{HashMap, HashSet};

use serde_json::{Value as J, json};

/// The query Content subscribes with.
#[cfg_attr(not(test), expect(dead_code, reason = "Content's side of F5 subscribes with it, wired in the next commit"))]
pub fn query() -> String {
    json!({ "effects": nucleus::shader_effect::NAMESPACE }).to_string()
}

/// Whether `query` is the effects query.
pub fn parse(query: &str) -> bool {
    serde_json::from_str::<J>(query)
        .ok()
        .and_then(|v| v.as_object().filter(|o| o.len() == 1).and_then(|o| o.get("effects").and_then(J::as_str).map(|ns| ns == nucleus::shader_effect::NAMESPACE)))
        .unwrap_or(false)
}

/// What a sync event may change in the result.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Change {
    /// Everything (a refresh after missed facts).
    pub all: bool,
    /// Records whose `lince.wgsl` extension was set, changed or cleared.
    pub extensions: Vec<String>,
    /// Records whose quantity changed, or that were deleted.
    pub records: Vec<String>,
}

impl Change {
    /// What `event` may change; `None` for an event that changes no data.
    pub fn of(event: &transport::SyncEvent) -> Option<Change> {
        use transport::SyncEvent as E;
        let mut c = Change::default();
        match event {
            E::Fact(f) => c.fact(f),
            E::Facts(fs) => fs.iter().for_each(|f| c.fact(f)),
            E::Refresh => c.all = true,
            _ => return None,
        }
        Some(c)
    }

    fn fact(&mut self, f: &nucleus::fact::Fact) {
        let payload = f.payload.as_deref().and_then(|p| serde_json::from_str::<J>(p).ok());
        let field = |k: &str| payload.as_ref().and_then(|p| p.get(k));
        if field("extension").and_then(J::as_str) == Some(nucleus::shader_effect::NAMESPACE) {
            self.extensions.push(f.record_uid.clone());
        } else if field("deleted").and_then(J::as_bool) == Some(true) || !f.delta.is_zero() {
            self.records.push(f.record_uid.clone());
        }
    }

    /// Whether this change can change a result whose Records are `members`.
    pub fn concerns(&self, members: &HashSet<&str>) -> bool {
        self.all || !self.extensions.is_empty() || self.records.iter().any(|r| members.contains(r.as_str()))
    }
}

/// The effects query as a computed subscription (`super::computed`).
#[derive(Clone, Copy, Debug, Default)]
pub struct Effects;

impl super::computed::Query for Effects {
    /// D4: only a batch that touches a `lince.wgsl` extension, or a member's quantity or life; a
    /// refresh, always; nothing else.
    fn concerns(&self, event: &super::computed::Event<'_>, rows: Option<&[J]>) -> bool {
        let super::computed::Event::Sync(event) = event else { return false };
        Change::of(event).is_some_and(|c| c.concerns(&rows.map(members).unwrap_or_default()))
    }

    fn rows<'a>(&'a self, engine: &'a engine::Engine) -> super::computed::Rows<'a> {
        Box::pin(rows(engine))
    }
}

/// The uids of a result's rows.
pub fn members(rows: &[J]) -> HashSet<&str> {
    rows.iter().filter_map(|r| r.get("uid").and_then(J::as_str)).collect()
}

/// The result: each live Record with the extension, by uid.
pub async fn rows(engine: &engine::Engine) -> Result<Vec<J>, String> {
    let namespace = nucleus::shader_effect::NAMESPACE;
    let effects = store::records::all_extensions(&engine.store.pool, namespace).await.map_err(|e| e.to_string())?;
    if effects.is_empty() {
        return Ok(Vec::new());
    }
    let quantities = quantities(engine, effects.keys().map(String::as_str)).await?;
    Ok(rows_of(effects, &quantities))
}

/// Rows from the extensions by uid and the quantities by uid, ordered by uid.
pub fn rows_of(effects: HashMap<String, J>, quantities: &HashMap<String, J>) -> Vec<J> {
    let mut rows: Vec<J> = effects
        .into_iter()
        .map(|(uid, extension)| {
            let quantity = quantities.get(&uid).cloned().unwrap_or(J::Null);
            json!({ "uid": uid, "extension": extension.to_string(), "quantity": quantity })
        })
        .collect();
    rows.sort_by(|a, b| a["uid"].as_str().cmp(&b["uid"].as_str()));
    rows
}

/// The quantity of each of `uids`, in one query.
async fn quantities(engine: &engine::Engine, uids: impl Iterator<Item = &str>) -> Result<HashMap<String, J>, String> {
    use protein::{Include, Predicate, Protein, Source};
    let protein = Protein { source: Source::Record, filter: vec![Predicate::Any(uids.map(|u| Predicate::UidEq(u.to_string())).collect())], fields: Some(vec!["quantity".into()]), include: Include::default(), aggregate: None, order: Vec::new(), limit: None };
    let rows = protein::execute(&engine.store, &protein).await.map_err(|e| e.to_string())?;
    Ok(rows.into_iter().filter_map(|r| Some((r.get("uid")?.as_str()?.to_string(), r.get("quantity").cloned().unwrap_or(J::Null)))).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fact(record: &str, delta: i64, payload: Option<&str>) -> nucleus::fact::Fact {
        nucleus::fact::Fact {
            uid: format!("f-{record}-{delta}"),
            record_uid: record.to_string(),
            delta: nucleus::DecimalValue::from_integer(i128::from(delta)),
            at: chrono::DateTime::<chrono::Utc>::UNIX_EPOCH,
            actor_uid: None,
            cause: nucleus::fact::Cause::user_edit(),
            payload: payload.map(str::to_string),
            prev_hash: String::new(),
            hash: String::new(),
            signature: None,
        }
    }

    #[test]
    fn the_query_is_read_back_and_nothing_else_is_it() {
        assert!(parse(&query()));
        assert!(!parse(r#"{"effects":"lince.other"}"#));
        assert!(!parse(r#"{"source":"record"}"#));
        assert!(!parse("effects"));
    }

    /// D4: an unrelated batch concerns no result; an effect's extension changing concerns any; a
    /// quantity change or a deletion concerns a result holding that Record; a refresh, everything.
    #[test]
    fn only_batches_that_touch_an_effect_concern_the_result() {
        use transport::SyncEvent as E;
        let members: HashSet<&str> = ["r1", "r2"].into_iter().collect();
        let unrelated = E::Facts(vec![fact("r9", 3, None), fact("r1", 0, Some(r#"{"collab":true}"#)), fact("r2", 0, Some(r#"{"extension":"lince.message"}"#))]);
        assert!(!Change::of(&unrelated).expect("facts").concerns(&members), "another Record's quantity, a text edit, another extension");
        assert!(Change::of(&E::Fact(fact("r9", 0, Some(r#"{"extension":"lince.wgsl"}"#)))).expect("a fact").concerns(&members), "an effect set on a new Record");
        assert!(Change::of(&E::Fact(fact("r2", -4, None))).expect("a fact").concerns(&members), "a member's quantity");
        assert!(Change::of(&E::Fact(fact("r1", 0, Some(r#"{"deleted":true,"slug":null}"#)))).expect("a fact").concerns(&members), "a member deleted");
        assert!(!Change::of(&E::Fact(fact("r9", 0, Some(r#"{"deleted":true}"#)))).expect("a fact").concerns(&members), "another Record deleted");
        assert!(Change::of(&E::Refresh).expect("a refresh").concerns(&HashSet::new()));
        assert_eq!(Change::of(&E::Ephemeral), None, "no data changed");
    }

    #[test]
    fn rows_carry_the_extension_as_text_and_the_quantity() {
        let effects: HashMap<String, J> = [("b".to_string(), json!({ "revision": 1 })), ("a".to_string(), json!({ "revision": 2 }))].into_iter().collect();
        let quantities: HashMap<String, J> = [("a".to_string(), json!("-2"))].into_iter().collect();
        let rows = rows_of(effects, &quantities);
        assert_eq!(rows, [json!({ "uid": "a", "extension": "{\"revision\":2}", "quantity": "-2" }), json!({ "uid": "b", "extension": "{\"revision\":1}", "quantity": null })]);
        assert_eq!(members(&rows), ["a", "b"].into_iter().collect::<HashSet<_>>());
    }
}
