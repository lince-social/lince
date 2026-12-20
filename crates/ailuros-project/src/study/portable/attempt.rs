//! Journal attempts separately from the discardable field. A crash after
//! dispatch, a failed repeat and a competing run must all survive reopening.
use super::{Identity, Session};
use lince_ailuros_package::Role;
use serde::{Deserialize, Serialize};

const SCHEMA: &str = "ailuros.study-attempt/1";
pub(crate) const ROOT: &str = "experiments/attempts/";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Attempt {
    schema: String,
    key: Identity,
    sequence: u64,
    recipe: String,
    state: State,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum State {
    Started,
    Failed,
    Completed(String),
}

fn prefix(k: &Identity) -> String {
    format!("{ROOT}{}.{}/", k.kind, k.id)
}
pub fn supported(kind: &str) -> bool {
    matches!(kind, "elastic" | "heat" | "native" | "motion")
}

impl Attempt {
    fn path(&self) -> String {
        let phase = if self.state == State::Started { 0 } else { 1 };
        format!("{}{:020}-{phase}.json", prefix(&self.key), self.sequence)
    }
    fn decode(bytes: &[u8], path: &str) -> Result<Self, String> {
        if bytes.len() > 8192 {
            return Err("Review the saved worker outcome.".into());
        }
        let entry: Self = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
        Identity::new(&entry.key.kind, &entry.key.id)?;
        if entry.schema != SCHEMA
            || entry.path() != path
            || entry.sequence == 0
            || !lince_ailuros_package::manifest::is_digest(&entry.recipe)
            || matches!(&entry.state, State::Completed(hash) if !lince_ailuros_package::manifest::is_digest(hash))
        {
            return Err(format!(
                "Review the saved experiment and attempt identity · {path}"
            ));
        }
        Ok(entry)
    }
    fn read(s: &Session, k: &Identity) -> Result<Option<Self>, String> {
        let prefix = prefix(k);
        let mut last: Option<Self> = None;
        for (path, f) in s
            .sources()
            .range(prefix.clone()..)
            .take_while(|(p, _)| p.starts_with(&prefix))
        {
            let next = Self::decode(&f.bytes, path)?;
            if &next.key != k || f.role != Role::Source || !next.follows(last.as_ref()) {
                return Err(format!("Review the worker history · {path}"));
            }
            last = Some(next);
        }
        Ok(last)
    }
    fn follows(&self, prior: Option<&Self>) -> bool {
        match self.state {
            State::Started => prior.map_or(0, |a| a.sequence).checked_add(1) == Some(self.sequence),
            _ => prior.is_some_and(|a| {
                a.sequence == self.sequence && a.recipe == self.recipe && a.state == State::Started
            }),
        }
    }
    fn write(&self, s: &mut Session) -> Result<(), String> {
        s.stage_source(
            &self.path(),
            serde_json::to_vec(self).map_err(|e| e.to_string())?,
            Role::Source,
        )
        .map_err(|e| e.to_string())
    }
    pub fn start(s: &mut Session, kind: &str, id: &str) -> Result<Self, String> {
        let key = Identity::new(kind, id)?;
        let recipe = s.require_current(&key.recipe())?.digest.clone();
        let prior = Self::read(s, &key)?.map_or(0, |r| r.sequence);
        let r = Self {
            schema: SCHEMA.into(),
            key,
            recipe,
            sequence: prior.checked_add(1).ok_or("Attempt index exhausted.")?,
            state: State::Started,
        };
        r.write(s)?;
        Ok(r)
    }
    pub fn owns(&self, s: &Session) -> bool {
        self.state == State::Started
            && Self::read(s, &self.key).is_ok_and(|a| a.as_ref() == Some(self))
            && s.sources()
                .get(&self.key.recipe())
                .is_some_and(|input| input.digest == self.recipe)
    }
    pub fn end(mut self, s: &mut Session, completed: bool) -> Result<(), String> {
        if !self.owns(s) {
            return Err("The submitted study changed or was superseded.".into());
        }
        self.state = if completed {
            State::Completed(s.require_current(&self.key.result())?.digest.clone())
        } else {
            State::Failed
        };
        self.write(s)
    }
    pub fn check(s: &Session, kind: &str, id: &str) -> Result<(), String> {
        if !supported(kind) {
            return Ok(());
        }
        let k = &Identity::new(kind, id)?;
        let Some(entry) = Self::read(s, k)? else {
            return Ok(());
        };
        if s.require_current(&k.recipe())?.digest != entry.recipe {
            return Err("Stale result · recipe changed. Repeat the study.".into());
        }
        match entry.state {
            State::Started => Err("Worker has no completed reply. Repeat before comparing.".into()),
            State::Failed => Err("Worker failed. The earlier field is historical only.".into()),
            State::Completed(digest) => {
                let differs = match s.sources().get(&k.result()) {
                    Some(field) => field.digest != digest,
                    None => super::Selection::saved(s, kind, id)?
                        .is_some_and(|p| p.omit && p.output_sha256 != digest),
                };
                if differs {
                    return Err("Worker result does not match the saved attempt.".into());
                }
                Ok(())
            }
        }
    }
}

/// A filtered suffix could make an older successful run look current.
/// Omit the whole history with its field and receipt, or keep it intact.
pub(super) fn check_projection(s: &Session, members: &super::Members) -> Result<(), String> {
    for (path, file) in s
        .sources()
        .range(ROOT.to_owned()..)
        .take_while(|(p, _)| p.starts_with(ROOT))
    {
        if members.contains_key(path) {
            continue;
        }
        let key = Attempt::decode(&file.bytes, path)?.key;
        let group = prefix(&key);
        if members.contains_key(&key.result())
            || members.contains_key(&key.choice())
            || members
                .range(group.clone()..)
                .next()
                .is_some_and(|(p, _)| p.starts_with(&group))
        {
            return Err("Keep the complete worker history with the experiment result.".into());
        }
    }
    Ok(())
}

pub(crate) fn admit(s: &Session, path: &str, bytes: &[u8], role: Role) -> Result<(), String> {
    let next = Attempt::decode(bytes, path)?;
    if role != Role::Source
        || s.bytes_of(path).is_some()
        || !next.follows(Attempt::read(s, &next.key)?.as_ref())
        || next.recipe != s.require_current(&next.key.recipe())?.digest
    {
        return Err("Preserve the worker history. Submit a fresh attempt for this study.".into());
    }
    if let State::Completed(hash) = &next.state {
        let field = s.require_current(&next.key.result())?;
        if field.role != Role::Derived || hash != &field.digest {
            return Err("The worker result is missing or changed.".into());
        }
    }
    Ok(())
}
