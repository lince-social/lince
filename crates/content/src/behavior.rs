//! Narrow native operation entry points shared by direct and delegated input.
//! A Content thread never hands its callbacks to a caller.
use crate::{
    rows::{Action, NIL, NodeIdx},
    text::field::{Edit, Source},
    world::World,
};
use std::sync::Arc;

#[derive(Clone,Copy,Debug)]
pub enum NativeEvent {
    Activated,
    Pressed,
    Released,
    Cancelled,
    Value([f32;2], lince_wire::ValuePhase),
}

/// Notification of accepted native gestures only. Delegated operation dispatch
/// does not synthesize another source event.
pub struct NativeEvents(pub fn(&World, NodeIdx, NativeEvent));

impl World {
    pub(crate) fn native_event(&self, n: NodeIdx, event: NativeEvent) {
        if let Some(sink) = self.ext::<NativeEvents>() {
            (sink.0)(self, n, event);
        }
    }

    /// Stop public control walks here, including descendants. The single
    /// authorized Organ body may be inspected without revealing secret fields
    /// or other operator-only subtrees inside it.
    pub fn private_control_root(&self, node: NodeIdx, organ: Option<NodeIdx>) -> bool {
        self.rows.semantics.get(&node).is_some_and(|s| s.secret)
            || self.fields.get(&node).is_some_and(|s| s.field.secret)
            || (organ != Some(node)
                && self
                    .rows
                    .part_keys
                    .get(&node)
                    .is_some_and(|key| key.as_ref() == "geist-authority"))
    }

    /// For repeated controls, supply the stable native entity or part key.
    pub fn part_key(&mut self, n: NodeIdx, key: impl Into<Arc<str>>) {
        if self.rows.is_live(n) {
            self.rows.part_keys.insert(n, key.into());
        }
    }

    pub fn perform_action(&mut self, a: &Action, n: NodeIdx) -> bool {
        match a {
            Action::Id(id, args) => {
                let Some(run) = self.actions.get(*id as usize).cloned() else {
                    return false;
                };
                run(self, n, *args);
            }
            Action::Fn(run) => run(self, n),
        }
        true
    }

    pub fn control_permitted(&self, node: NodeIdx) -> bool {
        self.control_permitted_with_modal(node, self.has_live_modal())
    }

    pub fn has_live_modal(&self) -> bool {
        self.rows.semantics.iter().any(|(n, s)| {
            s.modal
                && self.rows.is_live(*n)
                && self
                    .items
                    .get(&self.rows.item[*n as usize])
                    .is_some_and(|i| i.is_live())
        })
    }

    pub fn control_permitted_with_modal(&self, node: NodeIdx, modal: bool) -> bool {
        if !self.rows.is_live(node) || !self.gate_allows(node) {
            return false;
        }
        let item = self.rows.item[node as usize];
        if self.is_inert(item)
            || !self
                .items
                .get(&item)
                .is_some_and(|i| i.is_live() && !i.presentational)
        {
            return false;
        }
        let mut n = node;
        let mut inside_modal = false;
        while n != NIL {
            if self.collapses_input(n) {
                return false;
            }
            if let Some(s) = self.rows.semantics.get(&n) {
                if s.disabled || s.secret {
                    return false;
                }
                inside_modal |= s.modal;
            }
            if self
                .fields
                .get(&n)
                .is_some_and(|f| f.field.secret || f.field.loading || f.field.is_composing())
            {
                return false;
            }
            n = self.rows.parent[n as usize];
        }
        inside_modal || !modal
    }

    /// Preserve the text filter, length limit, undo and collaboration path.
    pub fn enter_field(&mut self, node: NodeIdx, text: &str, replace: bool) -> Result<(), String> {
        if !self.control_permitted(node) {
            return Err("Field unavailable".into());
        }
        let fs = self.fields.get_mut(&node).ok_or("No editable field")?;
        if text.len() > 1 << 20 || text.chars().count() > fs.field.max_chars {
            return Err("Input exceeds the field limit".into());
        }
        // A repeated replacement is already committed. Preserve the current
        // caret and avoid creating a selection-only edit or another undo step.
        if replace && fs.field.text() == text {
            return Ok(());
        }
        if replace {
            fs.field.area_mut().select_all();
        }
        let edit = if replace && text.is_empty() {
            fs.field.area_mut().delete_selection()
        } else {
            fs.field.insert_text(&mut self.text, text, Source::Paste)
        };
        match edit {
            Edit::Text(sp) => {
                self.field_edited(node, &sp);
                self.field_changed(node);
                Ok(())
            }
            Edit::None if self.field_text(node) == Some(text) => Ok(()),
            _ => Err("Field declined the edit".into()),
        }
    }
}
