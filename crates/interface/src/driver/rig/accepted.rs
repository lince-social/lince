//! Accepted rig and bind revisions kept together on the one store (stage 038, architecture M1;
//! `lince_journal::model`).
//!
//! Accepting writes both payloads (their text forms, named by revision) beside the store, then
//! one edit: the rig revision as a definition (unless the store holds it), the bind revision as
//! a definition that requires that exact rig definition, and the character's one placement moved
//! to the new bind. The store refuses to remove a rig revision a bind requires, so the pair stays
//! together; earlier pairs stay as history. Reloading reads the placed bind, the rig it requires
//! and both payloads, and checks each payload against the revision its definition names.

use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use lince_journal::model::{Edit, ModelStore};
use lince_scene::doc::{Definition, DefinitionKind, DocOp, Document, Placement, Pose};
use lince_scene::ids::{ObjectId, RevisionId, SlotId};
use lince_scene::model::Text;
use lince_world::skin::{Bind, Revision, Rig, text};

const STORE: &str = "store";
const PAYLOADS: &str = "payloads";
const RIG: &str = "rig ";
const BIND: &str = "bind ";

/// An accepted pair.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pair {
    pub rig: Revision,
    pub bind: Revision,
    /// The store entry that accepted it; `None`: it was the accepted pair already.
    pub seq: Option<u64>,
    /// Bind revisions the store keeps.
    pub kept: usize,
}

/// A pair read back.
#[derive(Clone, Debug, PartialEq)]
pub struct Loaded {
    pub rig: Rig,
    pub bind: Bind,
    pub pair: Pair,
}

fn rig_name(rig: Revision) -> String {
    format!("{RIG}{rig}")
}

fn bind_name(bind: Revision, rig: Revision) -> String {
    format!("{BIND}{bind} of rig {rig}")
}

/// The revisions a bind definition's name gives.
fn parse_bind_name(name: &str) -> Option<(Revision, Revision)> {
    let rest = name.strip_prefix(BIND)?;
    let (bind, rig) = rest.split_once(" of rig ")?;
    Some((Revision::parse(bind)?, Revision::parse(rig)?))
}

fn payload(dir: &Path, kind: &str, revision: Revision) -> PathBuf {
    dir.join(PAYLOADS).join(format!("{kind}-{revision}.txt"))
}

/// Writes `text` to `path` durably (a temporary file, synced, then renamed).
fn write_payload(path: &Path, text: &str) -> Result<(), String> {
    let dir = path.parent().ok_or("a payload needs a folder")?;
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let tmp = path.with_extension("tmp");
    let mut f = fs::File::create(&tmp).map_err(|e| e.to_string())?;
    f.write_all(text.as_bytes()).map_err(|e| e.to_string())?;
    f.sync_all().map_err(|e| e.to_string())?;
    drop(f);
    fs::rename(&tmp, path).map_err(|e| e.to_string())
}

fn has_store(dir: &Path) -> bool {
    dir.join(STORE).join("chunks").is_dir()
}

/// The placed bind: its slot, its placement and its definition key.
fn placed(doc: &Document) -> Option<(SlotId, &Placement, RevisionId)> {
    doc.placements.iter().find_map(|(slot, p)| {
        let d = doc.definitions.get(&p.definition)?;
        d.name.starts_with(BIND).then_some((*slot, p, p.definition))
    })
}

fn kept(doc: &Document) -> usize {
    doc.definitions
        .values()
        .filter(|d| d.name.starts_with(BIND))
        .count()
}

fn definition(part: ObjectId, name: &str, requires: Vec<RevisionId>) -> Definition {
    Definition {
        part,
        name: Text::from(name),
        kind: DefinitionKind::Part,
        source: None,
        requires,
        local_only: false,
        slots: BTreeMap::new(),
    }
}

/// Accepts `rig` and `bind` together into the store in `dir` (made on first use). Refuses a
/// bind that is not valid for this exact rig revision.
pub fn accept(dir: &Path, rig: &Rig, bind: &Bind) -> Result<Pair, String> {
    let rig_text = text::rig(rig);
    let bind_text = text::bind(bind);
    let (rr, br) = (
        Revision::of(rig_text.as_bytes()),
        Revision::of(bind_text.as_bytes()),
    );
    if bind.rig != rr {
        return Err("the bind is of another rig revision: rebind it first".into());
    }
    bind.validate(rig).map_err(|e| e.to_string())?;
    write_payload(&payload(dir, "rig", rr), &rig_text)?;
    write_payload(&payload(dir, "bind", br), &bind_text)?;

    let store_dir = dir.join(STORE);
    let mut store = if has_store(dir) {
        ModelStore::open_dir(&store_dir)
            .map_err(|e| e.to_string())?
            .0
    } else {
        ModelStore::create_dir(&store_dir, Document::new()).map_err(|e| e.to_string())?
    };
    let doc = store.document();
    let (rig_name, bind_name) = (rig_name(rr), bind_name(br, rr));
    let find = |name: &str| {
        doc.definitions
            .iter()
            .find(|(_, d)| &*d.name == name)
            .map(|(k, _)| *k)
    };
    let part_of = |prefix: &str| {
        doc.definitions
            .values()
            .find(|d| d.name.starts_with(prefix))
            .map(|d| d.part)
    };
    let current = placed(doc);
    if let (Some(bind_key), Some((_, _, at))) = (find(&bind_name), current)
        && bind_key == at
    {
        return Ok(Pair {
            rig: rr,
            bind: br,
            seq: None,
            kept: kept(doc),
        });
    }
    let mut ops = Vec::new();
    let rig_key = match find(&rig_name) {
        Some(k) => k,
        None => {
            let key = RevisionId::generate();
            let part = part_of(RIG).unwrap_or_else(ObjectId::generate);
            ops.push(DocOp::Define {
                key,
                definition: definition(part, &rig_name, Vec::new()),
            });
            key
        }
    };
    let bind_key = match find(&bind_name) {
        Some(k) => k,
        None => {
            let key = RevisionId::generate();
            let part = part_of(BIND).unwrap_or_else(ObjectId::generate);
            ops.push(DocOp::Define {
                key,
                definition: definition(part, &bind_name, vec![rig_key]),
            });
            key
        }
    };
    let slot = match current {
        Some((slot, was, _)) => {
            ops.push(DocOp::Remove {
                slot,
                was: was.clone(),
            });
            slot
        }
        None => SlotId::generate(),
    };
    ops.push(DocOp::Place {
        slot,
        placement: Placement::new(bind_key, Pose::IDENTITY),
    });
    let edit = Edit {
        request: Text::from(format!("rig-bind-{br}-{}", store.next_seq()).as_str()),
        actor: None,
        ops,
    };
    let accepted = store.accept(&edit).map_err(|e| e.to_string())?;
    if store.snapshot_due() {
        store.snapshot().map_err(|e| e.to_string())?;
    }
    Ok(Pair {
        rig: rr,
        bind: br,
        seq: Some(accepted.receipt.seq),
        kept: kept(store.document()),
    })
}

/// Reads back the accepted pair from the store in `dir`.
pub fn reload(dir: &Path) -> Result<Loaded, String> {
    if !has_store(dir) {
        return Err("Nothing accepted yet.".into());
    }
    let (store, _opened) = ModelStore::open_dir(&dir.join(STORE)).map_err(|e| e.to_string())?;
    let doc = store.document();
    let (_, _, bind_key) = placed(doc).ok_or("the store places no bind")?;
    let bind_def = doc
        .definitions
        .get(&bind_key)
        .ok_or("the placed bind is not defined")?;
    let (br, rr) = parse_bind_name(&bind_def.name).ok_or("the bind's name is not readable")?;
    let rig_def = bind_def
        .requires
        .first()
        .and_then(|k| doc.definitions.get(k))
        .ok_or("the bind requires no rig")?;
    if &*rig_def.name != rig_name(rr).as_str() {
        return Err("the bind requires another rig revision than it names".into());
    }
    let read = |kind: &str, revision: Revision| -> Result<String, String> {
        let body = fs::read_to_string(payload(dir, kind, revision))
            .map_err(|e| format!("the accepted {kind} payload: {e}"))?;
        if Revision::of(body.as_bytes()) != revision {
            return Err(format!(
                "the accepted {kind} payload does not match its revision {revision}"
            ));
        }
        Ok(body)
    };
    let rig = text::read_rig(&read("rig", rr)?).map_err(|e| e.to_string())?;
    let bind = text::read_bind(&read("bind", br)?).map_err(|e| e.to_string())?;
    if bind.rig != rr || rig.revision() != rr {
        return Err("the bind and the rig are not of the same revision".into());
    }
    bind.validate(&rig).map_err(|e| e.to_string())?;
    Ok(Loaded {
        rig,
        bind,
        pair: Pair {
            rig: rr,
            bind: br,
            seq: None,
            kept: kept(doc),
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_journal::model::Refusal;
    use lince_scene::doc::DocError;
    use lince_world::skin::fixture;

    #[test]
    fn rig_and_bind_revisions_are_accepted_together_and_reload() {
        let dir = tempfile::tempdir().expect("a scratch folder");
        let rig = fixture::rig();
        let arm = fixture::arm();
        let mut bind = fixture::bind(&rig, &arm).expect("binds");
        assert_eq!(reload(dir.path()), Err("Nothing accepted yet.".to_string()));

        let first = accept(dir.path(), &rig, &bind).expect("accepted");
        assert_eq!((first.rig, first.bind), (rig.revision(), bind.revision()));
        assert!(first.seq.is_some());
        assert_eq!(first.kept, 1);
        // Accepting the same pair again writes nothing.
        assert_eq!(accept(dir.path(), &rig, &bind).expect("again").seq, None);

        // Edit a weight and accept it: a second bind revision of the same rig.
        let ring = arm.rings[6].vertices.clone();
        bind.set_weight(&rig, &ring, fixture::ELBOW, 0.6)
            .expect("edited");
        let second = accept(dir.path(), &rig, &bind).expect("accepted");
        assert_eq!(second.kept, 2);
        assert_ne!(second.bind, first.bind);

        let loaded = reload(dir.path()).expect("reloads");
        assert_eq!(loaded.rig, rig);
        assert_eq!(loaded.bind, bind);
        assert_eq!(loaded.pair.bind, second.bind);

        // The store will not drop the rig revision while a bind requires it.
        let (mut store, _) = ModelStore::open_dir(&dir.path().join(STORE)).expect("opens");
        let (key, def) = store
            .document()
            .definitions
            .iter()
            .find(|(_, d)| d.name.starts_with(RIG))
            .map(|(k, d)| (*k, d.clone()))
            .expect("the rig is defined");
        let refused = store.accept(&Edit {
            request: Text::from("drop-the-rig"),
            actor: None,
            ops: vec![DocOp::Undefine { key, was: def }],
        });
        assert!(matches!(
            refused,
            Err(Refusal::Op {
                error: DocError::InUse(_),
                ..
            })
        ));
    }

    #[test]
    fn a_stale_pair_is_refused_and_a_changed_payload_is_reported() {
        let dir = tempfile::tempdir().expect("a scratch folder");
        let rig = fixture::rig();
        let arm = fixture::arm();
        let bind = fixture::bind(&rig, &arm).expect("binds");
        let longer = fixture::longer_forearm(&rig);
        assert!(accept(dir.path(), &longer, &bind).is_err());
        let pair = accept(dir.path(), &rig, &bind).expect("accepted");
        let path = payload(dir.path(), "bind", pair.bind);
        let mut changed = fs::read_to_string(&path).expect("the payload");
        changed.push('\n');
        fs::write(&path, changed).expect("rewritten");
        let err = reload(dir.path()).expect_err("the payload changed");
        assert!(err.contains("does not match"), "{err}");
    }
}
