//! On-demand selection lookup. Reuse the same principal and conversation
//! projection as List. Keep only a page of summaries, never model contents,
//! argument values or observation history.
use super::*;
use nucleus::geist::BindingSelection;
use std::collections::BTreeMap;

const LIMIT: usize = 8;

impl Private {
    pub(in crate::geist) fn for_subject(
        &self,
        origin: Option<(String, String)>,
        selection: &BindingSelection,
        term: &str,
        status: Option<&str>,
    ) -> Result<Value, String> {
        if selection.owner.is_empty()
            || selection.owner.len() > 256
            || selection.subject.is_empty()
            || selection.subject.len() > 4096
            || selection
                .after
                .as_ref()
                .is_some_and(|s| s.is_empty() || s.len() > 256)
        {
            return Err("Choose a current owner, subject and valid page".into());
        }
        let mut page = BTreeMap::new();
        let mut more = false;
        self.visible_heads(origin, |head| {
            let id = &head.binding.uid;
            if selection.after.as_ref().is_some_and(|after| id <= after)
                || (!term.is_empty()
                    && !head.draft.name.to_lowercase().contains(term)
                    && !id.to_lowercase().contains(term))
            {
                return;
            }
            let here =
                |call: &Call| call.owner == selection.owner && call.subject == selection.subject;
            let inputs = head.draft.reads.values().filter(|c| here(c)).count();
            let outputs = head.draft.actions.iter().filter(|a| here(&a.call)).count();
            let roles = match &head.draft.runtime {
                Runtime::Graph(graph) => graph
                    .roles
                    .values()
                    .filter(|role| {
                        role.owner == selection.owner && role.members.contains(&selection.subject)
                    })
                    .count(),
                _ => 0,
            };
            if inputs + outputs + roles == 0 {
                return;
            }
            let mut row = head.summary();
            if status.is_some_and(|s| row["status"] != s) {
                return;
            }
            row["inputs"] = json!(inputs);
            row["outputs"] = json!(outputs);
            row["roles"] = json!(roles);
            page.insert(id.clone(), row);
            if page.len() > LIMIT {
                page.pop_last();
                more = true;
            }
        })?;
        let next = more.then(|| page.last_key_value().unwrap().0.clone());
        Ok(
            json!({"selection":selection,"items":page.into_values().collect::<Vec<_>>(),"next":next}),
        )
    }
}
