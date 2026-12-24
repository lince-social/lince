use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use serde_json::{Value as J, json};

pub const RULE: &str = nucleus::window_opening::RULE_NAMESPACE;
pub const WINDOW: &str = nucleus::window_opening::WINDOW_NAMESPACE;

pub fn namespace(name: &str) -> Option<&'static str> {
    [RULE, WINDOW].into_iter().find(|ns| *ns == name)
}

pub fn query(namespace: &str) -> String {
    json!({ "opening": namespace }).to_string()
}

pub fn parse(query: &str) -> Option<&'static str> {
    let value: J = serde_json::from_str(query).ok()?;
    let object = value.as_object().filter(|o| o.len() == 1)?;
    namespace(object.get("opening")?.as_str()?)
}

#[derive(Clone, Copy, Debug)]
pub struct Opening(pub &'static str);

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

#[derive(Clone, Debug, PartialEq)]
pub struct Save {
    pub namespace: &'static str,
    pub extension: J,
}

impl super::Adapter {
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
