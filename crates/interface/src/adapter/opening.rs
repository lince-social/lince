//! The Records that hold an opening preference (the Program's P-90; the old
//! `layout/desktop/opening/catalog.rs`): a result the adapter computes, every live Record with an
//! opening rule (`lince.park.opening-rule`) or a window's own opening overrides
//! (`lince.park.window-opening`) as a row with its `uid`, `extension` (the extension's JSON text)
//! and `head` (the Record's title).
//!
//! - **Computed** like the Records with a shader effect (`effects`): one read of the extension
//!   table by namespace, then the titles of those Records in one query.
//! - **Again only when a fact batch can change it**: a batch that sets, changes or clears an
//!   extension of that namespace, or that touches a Record already in the result (its title, its
//!   life); a refresh, always.
//!
//! **Saving** (the rule's editor, a window's overrides): the action `save-opening` on a Record
//! ([`Save`], parsed in `actions`) stores the extension whole through the engine's
//! `SetExtension`, after the product's own check of it (`nucleus::window_opening::revision`), so
//! a refusal names the rule it broke.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use serde_json::{Value as J, json};

/// The extension of an opening rule.
pub const RULE: &str = nucleus::window_opening::RULE_NAMESPACE;
/// The extension of one window's own opening overrides.
pub const WINDOW: &str = nucleus::window_opening::WINDOW_NAMESPACE;

/// `name` as one of the two opening extensions.
pub fn namespace(name: &str) -> Option<&'static str> {
    [RULE, WINDOW].into_iter().find(|ns| *ns == name)
}

/// The query Content subscribes with for the Records of `namespace`.
pub fn query(namespace: &str) -> String {
    json!({ "opening": namespace }).to_string()
}

/// The namespace `query` asks for, when it is an opening query.
pub fn parse(query: &str) -> Option<&'static str> {
    let value: J = serde_json::from_str(query).ok()?;
    let object = value.as_object().filter(|o| o.len() == 1)?;
    namespace(object.get("opening")?.as_str()?)
}

/// An opening query as a computed subscription (`super::computed`): the Records of its namespace.
#[derive(Clone, Copy, Debug)]
pub struct Opening(pub &'static str);

/// Whether fact `f` sets, changes or clears an extension of `namespace`, or touches one of
/// `members`.
fn touches(f: &nucleus::fact::Fact, namespace: &str, members: &HashSet<&str>) -> bool {
    let names = f
        .payload
        .as_deref()
        .and_then(|p| serde_json::from_str::<J>(p).ok())
        .is_some_and(|p| p.get("extension").and_then(J::as_str) == Some(namespace));
    names || members.contains(f.record_uid.as_str())
}

impl super::computed::Query for Opening {
    fn concerns(&self, event: &super::computed::Event<'_>, rows: Option<&[J]>) -> bool {
        use transport::SyncEvent as E;
        let super::computed::Event::Sync(event) = event else {
            return false;
        };
        let members = rows.map(super::effects::members).unwrap_or_default();
        match event {
            E::Fact(f) => touches(f, self.0, &members),
            E::Facts(fs) => fs.iter().any(|f| touches(f, self.0, &members)),
            E::Refresh => true,
            _ => false,
        }
    }

    fn rows<'a>(&'a self, engine: &'a engine::Engine) -> super::computed::Rows<'a> {
        Box::pin(rows(engine, self.0))
    }
}

/// The result: each live Record with the extension, by uid.
pub async fn rows(engine: &engine::Engine, namespace: &'static str) -> Result<Vec<J>, String> {
    let found = store::records::all_extensions(&engine.store.pool, namespace)
        .await
        .map_err(|e| e.to_string())?;
    if found.is_empty() {
        return Ok(Vec::new());
    }
    let heads = heads(engine, found.keys().map(String::as_str)).await?;
    Ok(rows_of(found, &heads))
}

/// Rows from the extensions by uid and the titles by uid, ordered by uid.
pub fn rows_of(found: HashMap<String, J>, heads: &HashMap<String, J>) -> Vec<J> {
    let mut rows: Vec<J> = found
        .into_iter()
        .map(|(uid, extension)| {
            let head = heads.get(&uid).cloned().unwrap_or(J::Null);
            json!({ "uid": uid, "extension": extension.to_string(), "head": head })
        })
        .collect();
    rows.sort_by(|a, b| a["uid"].as_str().cmp(&b["uid"].as_str()));
    rows
}

/// The title of each of `uids`, in one query.
async fn heads(
    engine: &engine::Engine,
    uids: impl Iterator<Item = &str>,
) -> Result<HashMap<String, J>, String> {
    use protein::{Include, Predicate, Protein, Source};
    let protein = Protein {
        source: Source::Record,
        filter: vec![Predicate::Any(
            uids.map(|u| Predicate::UidEq(u.to_string())).collect(),
        )],
        fields: Some(vec!["head".into()]),
        include: Include::default(),
        aggregate: None,
        order: Vec::new(),
        limit: None,
    };
    let rows = protein::execute(&engine.store, &protein)
        .await
        .map_err(|e| e.to_string())?;
    Ok(rows
        .into_iter()
        .filter_map(|r| {
            Some((
                r.get("uid")?.as_str()?.to_string(),
                r.get("head").cloned().unwrap_or(J::Null),
            ))
        })
        .collect())
}

/// An opening extension to store on a Record: what `save-opening` carries.
#[derive(Clone, Debug, PartialEq)]
pub struct Save {
    pub namespace: &'static str,
    /// The whole extension (`nucleus::window_opening::Rule` or `Window`), at its next revision.
    pub extension: J,
}

impl super::Adapter {
    /// Stores `save` on `record` through the engine's `SetExtension`, once the product's own
    /// check accepts it; the engine's refusal (a revision that does not follow the stored one, a
    /// limit) is the receipt's reason.
    pub(super) async fn opening_save(
        &mut self,
        record: Option<crate::bus::RecordId>,
        save: Save,
    ) -> Result<crate::bus::MutationOk, Arc<str>> {
        let Some(uid) =
            record.and_then(|r| super::lock(&self.interner).uid(r).map(|u| u.to_string()))
        else {
            return Err(Arc::from("unknown Record"));
        };
        nucleus::window_opening::revision(save.namespace, &save.extension)
            .map_err(Arc::<str>::from)?;
        self.act(engine::actions::Action::SetExtension {
            target: uid,
            namespace: save.namespace.into(),
            fds: save.extension,
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_two_opening_extensions_are_queries() {
        assert_eq!(parse(&query(RULE)), Some(RULE));
        assert_eq!(parse(&query(WINDOW)), Some(WINDOW));
        assert_eq!(parse(&query("lince.wgsl")), None);
        assert_eq!(
            parse(r#"{"opening":"lince.park.opening-rule","more":1}"#),
            None
        );
        assert_eq!(parse("not json"), None);
    }

    #[test]
    fn rows_carry_the_extension_as_text_and_the_title_in_uid_order() {
        let found = HashMap::from([
            ("r-b".to_string(), json!({ "revision": 1 })),
            ("r-a".to_string(), json!({ "revision": 2 })),
        ]);
        let heads = HashMap::from([("r-a".to_string(), json!("Terminals"))]);
        let rows = rows_of(found, &heads);
        assert_eq!(
            rows[0],
            json!({ "uid": "r-a", "extension": "{\"revision\":2}", "head": "Terminals" })
        );
        assert_eq!(rows[1]["head"], J::Null);
    }
}
