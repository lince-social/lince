use std::collections::{HashMap, HashSet};

use serde_json::{Value as J, json};

pub fn query() -> String {
    json!({ "effects": nucleus::shader_effect::NAMESPACE }).to_string()
}

pub fn parse(query: &str) -> bool {
    serde_json::from_str::<J>(query)
        .ok()
        .and_then(|v| {
            v.as_object().filter(|o| o.len() == 1).and_then(|o| {
                o.get("effects")
                    .and_then(J::as_str)
                    .map(|ns| ns == nucleus::shader_effect::NAMESPACE)
            })
        })
        .unwrap_or(false)
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Change {
    pub all: bool,
    pub extensions: Vec<String>,
    pub records: Vec<String>,
}

impl Change {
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
        let payload = f
            .payload
            .as_deref()
            .and_then(|p| serde_json::from_str::<J>(p).ok());
        let field = |k: &str| payload.as_ref().and_then(|p| p.get(k));
        if field("extension").and_then(J::as_str) == Some(nucleus::shader_effect::NAMESPACE) {
            self.extensions.push(f.record_uid.clone());
        } else if field("deleted").and_then(J::as_bool) == Some(true) || !f.delta.is_zero() {
            self.records.push(f.record_uid.clone());
        }
    }

    pub fn concerns(&self, members: &HashSet<&str>) -> bool {
        self.all
            || !self.extensions.is_empty()
            || self.records.iter().any(|r| members.contains(r.as_str()))
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Effects;

impl super::computed::Query for Effects {
    fn concerns(&self, event: &super::computed::Event<'_>, rows: Option<&[J]>) -> bool {
        let super::computed::Event::Sync(event) = event else {
            return false;
        };
        Change::of(event).is_some_and(|c| c.concerns(&rows.map(members).unwrap_or_default()))
    }

    fn rows<'a>(&'a self, engine: &'a engine::Engine) -> super::computed::Rows<'a> {
        Box::pin(rows(engine))
    }
}

pub fn members(rows: &[J]) -> HashSet<&str> {
    rows.iter()
        .filter_map(|r| r.get("uid").and_then(J::as_str))
        .collect()
}

pub async fn rows(engine: &engine::Engine) -> Result<Vec<J>, String> {
    let namespace = nucleus::shader_effect::NAMESPACE;
    let effects = store::records::all_extensions(&engine.store.pool, namespace)
        .await
        .map_err(|e| e.to_string())?;
    if effects.is_empty() {
        return Ok(Vec::new());
    }
    let quantities = quantities(engine, effects.keys().map(String::as_str)).await?;
    Ok(rows_of(effects, &quantities))
}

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

pub(super) async fn quantities(
    engine: &engine::Engine,
    uids: impl Iterator<Item = &str>,
) -> Result<HashMap<String, J>, String> {
    use protein::{Include, Predicate, Protein, Source};
    let protein = Protein {
        source: Source::Record,
        filter: vec![Predicate::Any(
            uids.map(|u| Predicate::UidEq(u.to_string())).collect(),
        )],
        fields: Some(vec!["quantity".into()]),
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
                r.get("quantity").cloned().unwrap_or(J::Null),
            ))
        })
        .collect())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Save {
    pub effect: Option<String>,
    pub program: String,
    pub text: String,
    pub base: Option<u64>,
    pub replace: bool,
}

impl Save {
    pub fn action(&self) -> String {
        json!({ "action": "save-effect", "effect": self.effect, "program": self.program, "text": self.text, "base": self.base, "replace": self.replace }).to_string()
    }
}

pub const CHANGED: &str =
    "The saved program changed since it was opened here. Save again to replace it.";

pub fn extension_with(current: Option<&J>, save: &Save) -> Result<J, String> {
    use nucleus::shader_effect::{Effect, Extension};
    let stored = |e: &Extension| serde_json::to_value(e).map_err(|e| e.to_string());
    let Some(current) = current else {
        if save.base.is_some() && !save.replace {
            return Err(CHANGED.into());
        }
        let effect = Effect {
            version: 1,
            mode: Default::default(),
            programs: [(save.program.clone(), save.text.clone())].into(),
            rules: Vec::new(),
            fallback: save.program.clone(),
            inputs: Default::default(),
            bindings: Vec::new(),
        };
        return stored(&Extension::single(1, effect));
    };
    let mut extension: Extension = serde_json::from_value(current.clone())
        .map_err(|e| format!("The saved effect does not read: {e}"))?;
    let id = save
        .effect
        .clone()
        .unwrap_or_else(|| extension.default_effect.clone());
    let Some(named) = extension.effects.get_mut(&id) else {
        return Err("This effect is no longer one of the Record's effects.".into());
    };
    let same = named
        .effect
        .programs
        .get(&save.program)
        .map(|saved| lince_wire::source_revision(saved))
        == save.base;
    if !(save.replace || save.base.is_some() && same) {
        return Err(CHANGED.into());
    }
    named
        .effect
        .programs
        .insert(save.program.clone(), save.text.clone());
    extension.revision = extension
        .revision
        .checked_add(1)
        .ok_or("The effect's revision cannot go higher.")?;
    stored(&extension)
}

impl super::Adapter {
    pub(super) async fn effect_save(
        &mut self,
        record: Option<crate::bus::RecordId>,
        save: Save,
    ) -> Result<crate::bus::MutationOk, std::sync::Arc<str>> {
        use std::sync::Arc;
        let Some(uid) =
            record.and_then(|r| super::lock(&self.interner).uid(r).map(|u| u.to_string()))
        else {
            return Err(Arc::from("unknown Record"));
        };
        let namespace = nucleus::shader_effect::NAMESPACE;
        if let Some((organ, _)) = record.and_then(|r| self.organ_of(r)) {
            let current = self
                .sharing
                .extension(&organ, &uid, namespace)
                .await
                .map_err(Arc::<str>::from)?;
            let fds = extension_with(current.as_ref(), &save).map_err(Arc::<str>::from)?;
            self.sharing
                .act(
                    &organ,
                    engine::actions::Action::SetExtension {
                        target: uid,
                        namespace: namespace.into(),
                        fds,
                    },
                )
                .await
                .map_err(Arc::<str>::from)?;
            return Ok(crate::bus::MutationOk {
                record_rev: 0,
                warnings: Vec::new(),
                created: None,
            });
        }
        let current =
            store::records::get_extension(&self.runtime.engine.store.pool, &uid, namespace)
                .await
                .map_err(|e| Arc::<str>::from(e.to_string()))?;
        let fds = extension_with(current.as_ref(), &save).map_err(Arc::<str>::from)?;
        self.act(engine::actions::Action::SetExtension {
            target: uid,
            namespace: namespace.into(),
            fds,
        })
        .await
    }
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

    #[test]
    fn only_batches_that_touch_an_effect_concern_the_result() {
        use transport::SyncEvent as E;
        let members: HashSet<&str> = ["r1", "r2"].into_iter().collect();
        let unrelated = E::Facts(vec![
            fact("r9", 3, None),
            fact("r1", 0, Some(r#"{"collab":true}"#)),
            fact("r2", 0, Some(r#"{"extension":"lince.message"}"#)),
        ]);
        assert!(
            !Change::of(&unrelated).expect("facts").concerns(&members),
            "another Record's quantity, a text edit, another extension"
        );
        assert!(
            Change::of(&E::Fact(fact(
                "r9",
                0,
                Some(r#"{"extension":"lince.wgsl"}"#)
            )))
            .expect("a fact")
            .concerns(&members),
            "an effect set on a new Record"
        );
        assert!(
            Change::of(&E::Fact(fact("r2", -4, None)))
                .expect("a fact")
                .concerns(&members),
            "a member's quantity"
        );
        assert!(
            Change::of(&E::Fact(fact(
                "r1",
                0,
                Some(r#"{"deleted":true,"slug":null}"#)
            )))
            .expect("a fact")
            .concerns(&members),
            "a member deleted"
        );
        assert!(
            !Change::of(&E::Fact(fact("r9", 0, Some(r#"{"deleted":true}"#))))
                .expect("a fact")
                .concerns(&members),
            "another Record deleted"
        );
        assert!(
            Change::of(&E::Refresh)
                .expect("a refresh")
                .concerns(&HashSet::new())
        );
        assert_eq!(Change::of(&E::Ephemeral), None, "no data changed");
    }

    #[test]
    fn rows_carry_the_extension_as_text_and_the_quantity() {
        let effects: HashMap<String, J> = [
            ("b".to_string(), json!({ "revision": 1 })),
            ("a".to_string(), json!({ "revision": 2 })),
        ]
        .into_iter()
        .collect();
        let quantities: HashMap<String, J> = [("a".to_string(), json!("-2"))].into_iter().collect();
        let rows = rows_of(effects, &quantities);
        assert_eq!(
            rows,
            [
                json!({ "uid": "a", "extension": "{\"revision\":2}", "quantity": "-2" }),
                json!({ "uid": "b", "extension": "{\"revision\":1}", "quantity": null })
            ]
        );
        assert_eq!(
            members(&rows),
            ["a", "b"].into_iter().collect::<HashSet<_>>()
        );
    }

    fn stored(revision: u64, low: &str, high: &str) -> J {
        json!({
            "revision": revision,
            "default_effect": "main",
            "effects": { "main": { "label": "Main", "effect": {
                "version": 1, "mode": { "kind": "surface" }, "programs": { "low": low, "high": high },
                "rules": [ { "operator": "less", "value": "0", "program": "low" } ],
                "fallback": "high"
            } } }
        })
    }

    fn save(program: &str, text: &str, base: Option<&str>) -> Save {
        Save {
            effect: None,
            program: program.into(),
            text: text.into(),
            base: base.map(lince_wire::source_revision),
            replace: false,
        }
    }

    #[test]
    fn a_save_replaces_one_program_at_the_next_revision_and_keeps_the_rest() {
        let typed = |j: J| {
            serde_json::from_value::<nucleus::shader_effect::Extension>(j).expect("an extension")
        };
        let current = stored(4, "fn low() {}", "fn high() {}");
        let got = extension_with(
            Some(&current),
            &save("high", "fn high() { }", Some("fn high() {}")),
        )
        .expect("saved");
        assert_eq!(
            typed(got),
            typed(stored(5, "fn low() {}", "fn high() { }")),
            "only that program and the revision"
        );
        let stale = save("high", "mine", Some("an older text"));
        assert_eq!(
            extension_with(Some(&current), &stale),
            Err(CHANGED.to_string())
        );
        let again = Save {
            replace: true,
            ..stale
        };
        assert_eq!(
            typed(extension_with(Some(&current), &again).expect("replaced")),
            typed(stored(5, "fn low() {}", "mine")),
            "saving again replaces it"
        );
        assert_eq!(
            extension_with(Some(&current), &save("gone", "x", Some("x"))),
            Err(CHANGED.to_string())
        );
        assert_eq!(
            extension_with(Some(&current), &save("high", "x", None)),
            Err(CHANGED.to_string())
        );
        let other = Save {
            effect: Some("glow".into()),
            ..save("high", "x", Some("fn high() {}"))
        };
        assert!(extension_with(Some(&current), &other).is_err());
        assert!(
            extension_with(
                Some(&json!({ "revision": "one" })),
                &save("high", "x", None)
            )
            .is_err_and(|e| e.starts_with("The saved effect does not read"))
        );
    }

    #[test]
    fn a_first_save_makes_a_surface_effect_of_the_one_program() {
        let got = extension_with(None, &save("main", nucleus::shader_effect::GRADIENT, None))
            .expect("made");
        let extension: nucleus::shader_effect::Extension =
            serde_json::from_value(got).expect("an extension");
        assert_eq!(
            (extension.revision, extension.default_effect.as_str()),
            (1, "main")
        );
        let effect = extension.selected(None).expect("the default effect");
        assert_eq!(
            effect.selected(Some("3")),
            "main",
            "the fallback is the program"
        );
        assert_eq!(
            effect.programs.get("main").map(String::as_str),
            Some(nucleus::shader_effect::GRADIENT)
        );
        extension.validate().expect("the product's check");
        assert_eq!(
            extension_with(None, &save("main", "x", Some("what was saved"))),
            Err(CHANGED.to_string()),
            "the effect went under the document"
        );
    }
}
