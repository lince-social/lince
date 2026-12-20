//! On-demand comparisons use the undo entries that the guarded writer
//! actually published. A successful preview alone creates no history.
use super::{Applied, Session, Staged, edit::Undoable};
use crate::objects::ObjectRef;

pub struct SourceEdit<'a> {
    pub applied: &'a Applied,
    pub before: Option<&'a Staged>,
    pub after: &'a Staged,
    pub dependents: Vec<ObjectRef>,
    /// The context of a change can itself have been edited since.
    owner: &'a Session,
    changes: &'a [Undoable],
}
impl SourceEdit<'_> {
    /// A companion file before this change, including other members of
    /// the same transaction. An explicit creation has no previous value.
    pub fn prior(&self, path: &str) -> Option<&Staged> {
        match self.changes.iter().find_map(|e| e.before.get(path)) {
            Some(m) => m.as_ref(),
            None => self.owner.sources().get(path),
        }
    }
}
impl Session {
    pub fn last_edit(&self, path: &str) -> Result<SourceEdit<'_>, String> {
        let i = self
            .undo
            .iter()
            .rposition(|e| e.before.contains_key(path))
            .ok_or_else(|| {
                format!(
                    "No local edit of {path}. The accepted snapshot and the draft are separate."
                )
            })?;
        let e = &self.undo[i];
        let after = self
            .sources()
            .get(path)
            .ok_or_else(|| format!("{path} was removed."))?;
        if !e.holds(path, Some(after)) {
            return Err(format!(
                "{path} was replaced outside this edit. Compare with the accepted revision instead."
            ));
        }
        let mut dependents = self.affected_by(&[path.to_owned()]);
        dependents.extend(e.applied.stale.iter().cloned());
        dependents.sort();
        dependents.dedup();
        Ok(SourceEdit {
            applied: &e.applied,
            before: e.before[path].as_ref(),
            after,
            dependents,
            owner: self,
            changes: &self.undo[i..],
        })
    }
}
