//! Reopen the actual ECAD artifacts and return private, reusable candidates.
//! A revision or digest from one layer cannot stand in for another layer.
use super::{Command, Document, Id, LocalEdit, Value, json};
use lince_ecad::{catalogue::Fork, prototype::Prototype};

fn bytes(value: &Value) -> Result<Vec<u8>, String> {
    serde_json::to_vec(value).map_err(|e| e.to_string())
}

fn digest(data: &[u8]) -> String {
    blake3::hash(data).to_hex().to_string()
}

pub(super) struct Source {
    pub(super) doc: Document,
    pub(super) hash: String,
}

impl Source {
    pub(super) fn open(
        source: Value,
        revision: u64,
        source_digest: Option<String>,
    ) -> Result<Self, String> {
        let doc = Document::reopen(&bytes(&source)?)?;
        if doc.revision() != revision {
            return Err("Stale source revision".into());
        }
        let hash = digest(&doc.save()?);
        if source_digest.is_some_and(|expected| expected != hash) {
            return Err("The source changed outside this study".into());
        }
        Ok(Self { doc, hash })
    }

    pub(super) fn prototype(
        self,
        id: Id,
        saved: Option<Value>,
        expected: u64,
        expected_hash: Option<String>,
        command: Command,
    ) -> Result<Value, String> {
        let mut bench = match saved {
            Some(value) => Prototype::reopen(&self.doc, &bytes(&value)?)?,
            None => Prototype::new(id, &self.doc),
        };
        let before = digest(&bench.save()?);
        if expected_hash.is_some_and(|hash| before != hash) {
            return Err("Prototype changed outside this study".into());
        }
        let preview = bench.preview(&self.doc, expected, &command)?;
        if preview.topology.prototype != id {
            return Err("Selected prototype identity changed".into());
        }
        bench.accept(&self.doc, expected, &command)?;
        let saved = bench.save()?;
        let topology = Prototype::reopen(&self.doc, &saved)?.topology(&self.doc)?;
        if topology.pin_hole != preview.topology.pin_hole
            || topology.hole_net != preview.topology.hole_net
            || topology.revision != preview.topology.revision
        {
            return Err("Reopened bench differs from its connection preview".into());
        }
        // Pin is a compound identity. Preserve its two coordinates as data
        // instead of constructing a lossy string key in the JSON result.
        let contacts = topology.pin_hole.into_iter().collect::<Vec<_>>();
        Ok(json!({
            "revision":self.doc.revision(),"source_digest":self.hash,
            "prototype_id":id,"prototype":bench,"prototype_revision":topology.revision,
            "previous_prototype_digest":before,"prototype_digest":digest(&saved),
            "contacts":contacts,"nets":topology.nets,"hole_net":topology.hole_net,
            "changes":preview.changes,"successors":preview.successors,
            "fidelity":"Ideal contact topology on the simulated bench. No physical device was changed."
        }))
    }

    pub(super) fn catalogue(
        mut self,
        part: Id,
        saved: Value,
        expected: u64,
        expected_hash: Option<String>,
        edit: LocalEdit,
        same_revision: Vec<LocalEdit>,
    ) -> Result<Value, String> {
        if same_revision.len() >= 1024 {
            return Err("Split this part review into bounded changes".into());
        }
        let mut fork = Fork::reopen(&bytes(&saved)?)?;
        let before = digest(&fork.save()?);
        if fork.version() != expected || expected_hash.is_some_and(|hash| before != hash) {
            return Err("The catalogue fork changed outside this study".into());
        }
        let previous = self.doc.revision();
        fork.edit_all(&mut self.doc, part, std::iter::once(edit).chain(same_revision))?;
        let document = self.doc.save()?;
        let saved = fork.save()?;
        let reopened = Document::reopen(&document)?;
        let updated = Fork::reopen(&saved)?;
        let installed = reopened.design().parts.get(&part).ok_or("Missing edited part")?;
        if serde_json::to_value(updated.part()?).map_err(|e| e.to_string())?
            != serde_json::to_value(installed).map_err(|e| e.to_string())?
        {
            return Err("Reopened fork and installed part diverged".into());
        }
        let instances = reopened.design().instances.iter()
            .filter_map(|(&id, instance)| (instance.part == part).then_some(id))
            .collect::<Vec<_>>();
        Ok(json!({
            "source_revision":previous,"source_digest":self.hash,"revision":reopened.revision(),
            "document":reopened,"digest":digest(&document),"part":part,"instances":instances,
            "previous_fork_digest":before,"fork_digest":digest(&saved),
            "fork_version":updated.version(),"fork":updated,"changes":updated.local_changes(),
            "fidelity":"Local catalogue mapping only. Upstream files and the source document are unchanged."
        }))
    }
}
