//! Match authored Area properties against the issuing Cell's Protein rows before
//! the Content adapter converts exact quantities to display numbers.
use super::{computed, translate};
use nucleus::property_rule::PropertyRule;
use serde_json::{Value, json};
use std::collections::BTreeSet;

const PREFIX: &str = "canvas.kanban.properties ";

pub(crate) fn spec(source: &str, all: bool, rules: &[PropertyRule]) -> String {
    format!("{PREFIX}{}", json!([source, all, rules]))
}

pub(super) struct Filter {
    source: protein::Protein,
    all: bool,
    rules: Vec<PropertyRule>,
}

impl Filter {
    pub(super) fn parse(spec: &str) -> Option<Result<Self, String>> {
        let body = spec.strip_prefix(PREFIX)?;
        Some((|| {
            let (source, all, rules): (String, bool, Vec<PropertyRule>) =
                serde_json::from_str(body).map_err(|e| e.to_string())?;
            if rules.len() > 16 || rules.iter().any(|rule| !rule.validate()) {
                return Err(
                    "A Kanban Area supports up to sixteen valid Record property rules.".into(),
                );
            }
            let (source, _) = translate::split_arrange(&source)?;
            if source.source != protein::Source::Record || source.aggregate.is_some() {
                return Err("Kanban properties require individual Record rows.".into());
            }
            Ok(Self { source, all, rules })
        })())
    }
}

impl computed::Query for Filter {
    fn concerns(&self, event: &computed::Event<'_>, _: Option<&[Value]>) -> bool {
        event.data() || event.projection()
    }

    fn rows<'a>(&'a self, engine: &'a engine::Engine) -> computed::Rows<'a> {
        Box::pin(async move {
            let rows = protein::execute(&engine.store, &self.source)
                .await
                .map_err(|e| e.to_string())?;
            let mut ids = BTreeSet::new();
            for row in &rows {
                let Some(uid) = row["uid"].as_str() else {
                    continue;
                };
                let mut rules = self.rules.iter();
                let matched = if self.all {
                    rules.all(|r| r.matches(row))
                } else {
                    rules.any(|r| r.matches(row))
                };
                if matched && !self.rules.is_empty() {
                    ids.insert(uid);
                }
            }
            Ok(ids.into_iter().map(|uid| json!({"uid":uid})).collect())
        })
    }
}
