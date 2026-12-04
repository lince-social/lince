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
//!
//! **Saving a program** (F5's editor, the Program's P-78): the action `save-effect` on a Record
//! ([`Save`], parsed in `actions`) stores the Record's extension with that one program's text
//! replaced, at the next revision, through the engine's `SetExtension`, which checks the whole
//! extension as the product does. The extension is read from the store when the action runs, so
//! whatever else changed in it meanwhile is kept; the save is refused ([`CHANGED`]) only when
//! that program's saved text is no longer the one the editor's document stands on, and the user
//! saving again replaces it. A Record with no effect gets a surface effect of that one program.

use std::collections::{HashMap, HashSet};

use serde_json::{Value as J, json};

/// The query Content subscribes with.
pub fn query() -> String {
    json!({ "effects": nucleus::shader_effect::NAMESPACE }).to_string()
}

/// Whether `query` is the effects query.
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

    /// Whether this change can change a result whose Records are `members`.
    pub fn concerns(&self, members: &HashSet<&str>) -> bool {
        self.all
            || !self.extensions.is_empty()
            || self.records.iter().any(|r| members.contains(r.as_str()))
    }
}

/// The effects query as a computed subscription (`super::computed`).
#[derive(Clone, Copy, Debug, Default)]
pub struct Effects;

impl super::computed::Query for Effects {
    /// D4: only a batch that touches a `lince.wgsl` extension, or a member's quantity or life; a
    /// refresh, always; nothing else.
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

/// The uids of a result's rows.
pub fn members(rows: &[J]) -> HashSet<&str> {
    rows.iter()
        .filter_map(|r| r.get("uid").and_then(J::as_str))
        .collect()
}

/// The result: each live Record with the extension, by uid.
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

/// One program of a Record's effect to save (F5's editor): what `save-effect` carries.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Save {
    /// The effect within the extension; `None`: its default effect.
    pub effect: Option<String>,
    /// The program's name within the effect.
    pub program: String,
    /// Its new text.
    pub text: String,
    /// The revision (`lince_wire::source_revision`) of the saved text the editor's document stands
    /// on; `None` when the Record had no effect when the document opened.
    pub base: Option<u64>,
    /// The user saved again after [`CHANGED`]: the saved program is replaced whatever it is.
    pub replace: bool,
}

impl Save {
    /// The action Content sends for this save; `actions::parse` reads it back.
    pub fn action(&self) -> String {
        json!({ "action": "save-effect", "effect": self.effect, "program": self.program, "text": self.text, "base": self.base, "replace": self.replace }).to_string()
    }
}

/// Why a save is refused when the saved program is not the one the document stands on.
pub const CHANGED: &str =
    "The saved program changed since it was opened here. Save again to replace it.";

/// The extension to store for `save`: `current` (the stored one, if any) with that program's text
/// replaced and the revision one higher, everything else as it is; with no stored extension, a
/// surface effect of that one program at revision 1. Refused with [`CHANGED`] when the saved
/// program is not the one `save.base` names (changed, removed, or made meanwhile), unless
/// `save.replace`.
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
    /// Saves one program of the effect of `record` (the action's Record): the stored extension
    /// with that program replaced ([`extension_with`]) through the engine's `SetExtension`, whose
    /// refusal (a program the product's check refuses, a limit) is the receipt's reason.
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

    /// D4: an unrelated batch concerns no result; an effect's extension changing concerns any; a
    /// quantity change or a deletion concerns a result holding that Record; a refresh, everything.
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

    /// One program is replaced at the next revision and the rest of the extension is kept; a save
    /// standing on another text than the saved one is refused until the user saves again.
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

    /// A Record with no effect gets a surface effect of the one program, at revision 1, which the
    /// product's own check accepts; an effect removed under an open document is refused first.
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
