//! A purchased part can stay on the Commodity bench. Taking the supplier
//! model into Custom needs a current rights decision on the pinned source
//! and a reproducible conversion from the local closure.
use super::*;
use crate::{
    dependencies::{Phase, Tri},
    parts,
};
use lince_ecad::{
    catalogue::{ArtifactKind, Permission},
    kicad::sheet::SheetFile,
};
use lince_mixed_signal::{
    behavior::spice,
    dialect::{PassiveModel, Profile, Provenance},
};
pub const ROOT: &str = "evidence/supplier-models/";
const SCHEMA: &str = "ailuros.supplier-model-review/1";
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Review {
    pub id: String,
    pub project: String,
    pub owner: String,
    pub by: String,
    pub dependency: String,
    pub decision_by: String,
    pub terms: String,
    pub revision: String,
    pub file: String,
    pub model_digest: String,
    pub fork: String,
    pub package_digest: String,
    pub source_digest: String,
    pub redistribution: String,
    pub evaluator: String,
}

fn fork(d: &behavior::Definition) -> Option<&str> {
    let (path, _) = d
        .provenance
        .origin
        .strip_prefix("imported from ")?
        .rsplit_once(" · packed ")?;
    path.starts_with(parts::DIRECTORY).then_some(path)
}

impl Review {
    pub fn path(id: &str) -> String {
        format!("{ROOT}{id}.json")
    }
    pub fn prepare(
        s: &Session,
        id: &str,
        file: &str,
        dependency: &str,
        owner: &str,
        by: &str,
    ) -> Result<Self, String> {
        name(id)?;
        for (label_text, v) in [
            ("model owner", owner),
            ("reviewer", by),
            ("inventory item", dependency),
        ] {
            label(label_text, v)?
        }
        if !file.starts_with("experiments/") || !file.ends_with(".json") {
            return Err("Choose a published project model.".into());
        }
        let bytes = s.require_current(file)?.bytes.as_slice();
        let d = behavior::parse(bytes).map_err(|e| e.to_string())?;
        d.check(&behavior::Limits::default())
            .map_err(|e| e.to_string())?;
        let path = fork(&d).ok_or("Choose the model imported from a kept supplier part.")?;
        let data = &s.require_current(path)?.bytes;
        let package = parts::pinned(path, data)?;
        let package_digest = sha256_hex(data);
        let source = package
            .file(ArtifactKind::Simulation)
            .ok_or("Supplier model absent from the permitted closure.")?;
        if !package
            .inspection
            .artifacts_of(ArtifactKind::Simulation)
            .any(|a| a.path == source.path && a.rights.local_use == Permission::Allowed)
        {
            return Err("Record permission for local use of this simulation source.".into());
        }
        if d.provenance.digest.as_ref() != Some(&source.sha256)
            || sha256_hex(&source.bytes) != source.sha256
        {
            return Err("Review the new supplier model against the original pinned source.".into());
        }
        let decisions = s.verified_review();
        let decision = decisions
            .decision(dependency)
            .ok_or("Record a decision in Project → Dependencies first.")?;
        let at = decisions
            .recorded_at(dependency)
            .ok_or("Pin the decision to the model source or kept part.")?;
        if !decision.accepted
            || (at != source.sha256 && at != package_digest)
            || decisions.status(dependency).available != Tri::Yes
        {
            return Err(format!(
                "Review {dependency} for local use at {} or the part digest {package_digest}.",
                source.sha256
            ));
        }
        if let Err(blocked) = decisions.adoptable(Phase::Custom) {
            if let Some(b) = blocked.into_iter().find(|b| b.item == dependency) {
                return Err(b.to_string());
            }
        }
        let ports = d.ports.iter().map(String::as_str).collect::<Vec<_>>();
        let source_text = std::str::from_utf8(&source.bytes).map_err(|e| e.to_string())?;
        let passive = PassiveModel::parse(
            Profile::PassiveSpiceV1,
            source_text,
            &ports,
            Provenance {
                revision: source.sha256.clone(),
                origin: format!("{path} · packed {}", source.path),
                reuse_terms: format!(
                    "packed in the kept part because local use allows it; redistribution {:?}",
                    source.redistribute
                ),
            },
        )
        .map_err(|e| e.to_string())?;
        let document = spice::document(&passive, &ports, &d.id, &d.evaluator, &source.sha256)
            .map_err(|e| e.to_string())?;
        let mut regenerated = serde_json::to_vec_pretty(&document).map_err(|e| e.to_string())?;
        regenerated.push(b'\n');
        if regenerated.as_slice() != bytes {
            return Err("The source does not reproduce this revision. Keep edits separate from supplier adoption.".into());
        }
        Ok(Self {
            id: id.into(),
            project: s.project().0.clone(),
            owner: owner.into(),
            by: by.into(),
            dependency: dependency.into(),
            decision_by: decision.recorded_by.clone(),
            terms: sha256_hex(
                format!(
                    "{}\n{decision:?}",
                    decisions.terms(dependency).ok_or("No terms.")?
                )
                .as_bytes(),
            ),
            revision: package.catalogue_revision.clone(),
            file: file.into(),
            model_digest: sha256_hex(bytes),
            fork: path.into(),
            package_digest,
            source_digest: source.sha256.clone(),
            redistribution: source.redistribute.says().into(),
            evaluator: d.evaluator.clone(),
        })
    }
    pub fn text(&self) -> String {
        format!(
            "{} · {} · owner {} · {} reviewed by {} · source {} · catalogue {} · reproduced byte for byte with {} · redistribution {} · Custom reviewer {}",
            self.id,
            self.file,
            self.owner,
            self.dependency,
            self.decision_by,
            self.source_digest,
            self.revision,
            self.evaluator,
            self.redistribution,
            self.by
        )
    }
    fn verify(&self, s: &Session) -> Result<(), String> {
        let current = Self::prepare(
            s,
            &self.id,
            &self.file,
            &self.dependency,
            &self.owner,
            &self.by,
        )?;
        if current != *self {
            return Err("The model, rights or source changed. Repeat the supplier review.".into());
        }
        Ok(())
    }
    pub fn record(&self, s: &mut Session) -> Result<String, String> {
        self.verify(s)?;
        keep(s, &Self::path(&self.id), SCHEMA, Role::Evidence, self)?;
        Ok(self.text())
    }
}
pub(in crate::acceptance::campaign) fn admit(
    s: &Session,
    path: &str,
    bytes: &[u8],
    role: Role,
) -> Result<(), String> {
    let entry: Entry<Review> = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    if entry.schema != SCHEMA || path != Review::path(&entry.body.id) || role != Role::Evidence {
        return Err("Keep supplier adoption as a named evidence record.".into());
    }
    entry.body.verify(s)
}

pub fn custom(s: &Session) -> Result<(), String> {
    let mut selected = BTreeSet::new();
    for (path, source) in s.sources() {
        if path == crate::sources::MODEL_SELECTIONS_PATH {
            for selection in
                crate::sources::read_model_selections(&source.bytes).map_err(|e| e.to_string())?
            {
                let current = s.require_current(&selection.file)?;
                let d = behavior::parse(&current.bytes)
                    .map_err(|e| format!("{} · {e}", selection.file))?;
                if selection.digest != current.digest
                    || d.id != selection.model
                    || d.revision != selection.model_revision
                {
                    return Err(format!(
                        "{} needs its selected model revision and digest at {}.",
                        selection.occurrence, selection.file
                    ));
                }
                selected.insert((selection.file, selection.model_revision, selection.digest));
            }
        }
        if path.starts_with("electronics/") && path.ends_with(".kicad_sch") {
            let sheet = SheetFile::parse(path, &source.bytes)?;
            for instance in sheet.symbols() {
                let property = |name: &str| {
                    instance
                        .properties
                        .iter()
                        .find(|p| p.key == name)
                        .or_else(|| {
                            sheet
                                .lib_symbols()
                                .iter()
                                .find(|lib| lib.name == instance.lib_id)
                                .and_then(|lib| lib.property(name))
                        })
                        .map(|p| p.value.trim())
                        .filter(|v| !v.is_empty())
                };
                if let Some(link) = property(MODEL_PROPERTY) {
                    let (file, revision) = link.rsplit_once('#').ok_or_else(|| {
                        format!("Review the behavior link on {}.", instance.reference)
                    })?;
                    let digest = property(MODEL_DIGEST_PROPERTY).ok_or_else(|| {
                        format!("Pin the behavior digest on {}.", instance.reference)
                    })?;
                    selected.insert((file.into(), revision.into(), digest.into()));
                }
            }
        }
    }
    for (file, revision, digest) in selected {
        let current = s.require_current(&file)?;
        let d = behavior::parse(&current.bytes).map_err(|e| format!("{file} · {e}"))?;
        if current.digest != digest || d.revision != revision {
            return Err(format!(
                "Stale model pin · review {file} revision {revision} before Custom adoption."
            ));
        }
        let Some(path) = fork(&d) else {
            if d.provenance
                .origin
                .strip_prefix("imported from ")
                .is_some_and(|p| p.starts_with(parts::DIRECTORY))
            {
                return Err(format!(
                    "Import {file} from its pinned supplier package before Custom adoption."
                ));
            }
            continue;
        };
        let mut why = format!(
            "Review supplier model {file} from {path} under Acceptance before Custom adoption."
        );
        let mut found = false;
        for id in ids(s, ROOT) {
            let Ok((review, _)) = read::<Review>(s, &Review::path(id), SCHEMA, Role::Evidence)
            else {
                continue;
            };
            if review.id != id || review.file != file {
                continue;
            }
            match review.verify(s) {
                Ok(()) => {
                    found = true;
                    break;
                }
                Err(e) => why = format!("{file} · {e}"),
            }
        }
        if !found {
            return Err(why);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::Seed;
    use crate::sources::{
        MODEL_SELECTIONS_PATH, ModelSelection, read_model_selections, write_model_selections,
    };
    use std::collections::BTreeMap;

    #[test]
    fn custom_checks_the_pinned_selection_before_classifying_the_supplier() {
        let (mut s, _) = Session::new_project("Supplier", Seed::Sheet).unwrap();
        let file = "experiments/track.json";
        let mut document = serde_json::json!({
            "schema":behavior::SCHEMA,
            "id":"track","revision":"1","interface":"track/1",
            "ports":["A","B"],"evaluator":behavior::EVALUATORS[0],
            "elements":[{"id":"part","kind":"resistor","pins":["A","B"],"ohms":{"value":1000.,"unit":"ohm"}}],
            "analyses":["dc"],"limits":{},"provenance":{
                "origin":"imported from electronics/parts/Example/R1/fork.json · packed r1.lib",
                "validation":"no supplier evidence"
            }
        });
        let bytes = serde_json::to_vec(&document).unwrap();
        let selection = ModelSelection {
            occurrence: "r1".into(),
            variant: "series".into(),
            interface_revision: "1".into(),
            model: "track".into(),
            model_revision: "1".into(),
            file: file.into(),
            digest: sha256_hex(&bytes),
            ports: BTreeMap::from([("A".into(), "1".into()), ("B".into(), "2".into())]),
            overrides: BTreeMap::new(),
        };
        let defined = write_model_selections(&[selection]).unwrap();
        let text = String::from_utf8(defined.clone()).unwrap();
        let duplicate = text.replacen("\"A\":", "\"\\u0041\":\"2\",\"A\":", 1);
        assert_ne!(text, duplicate);
        assert!(read_model_selections(duplicate.as_bytes()).is_err());
        s.stage_source(MODEL_SELECTIONS_PATH, defined, Role::Source)
            .unwrap();
        assert!(custom(&s).is_err());
        s.stage_source(file, bytes, Role::Source).unwrap();
        assert!(custom(&s).unwrap_err().contains("Review supplier model"));
        document["provenance"]["origin"] = "local".into();
        s.stage_source(file, serde_json::to_vec(&document).unwrap(), Role::Source)
            .unwrap();
        assert!(custom(&s).unwrap_err().contains("digest"));
    }
}
