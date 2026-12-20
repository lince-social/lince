//! The physical reference for a timed light. The graph the parts will see
//! comes from the contact table, including the actual ends of each jumper.
//! Keep a separate identity for the selected sockets, even if a change of
//! hole on the same conductor happens to leave the partition unchanged.
use super::super::circuit;
use crate::driver::experiment::{selected::Sheet, view::live};
use lince_ailuros_project::{
    bench::{Which, groups},
    session::{Session, sha256_hex},
};
use std::collections::BTreeSet;

pub(super) fn wired(session: &Session, drawn: Sheet) -> Result<(Sheet, String), String> {
    let (layout, contacts) = circuit::bench(session)?
        .ok_or("As wired needs a bench, its contacts and the lamp's seated leads")?;
    let mut jumpers = layout.jumper_parts();
    jumpers.retain(|part| contacts.rows().iter().any(|r| r.part == *part));
    for part in &jumpers {
        contacts
            .ends_of(part)
            .map_err(|e| format!("As wired · {e}"))?;
    }
    let mut seated = BTreeSet::new();
    let mut sockets = BTreeSet::new();
    for contact in contacts.rows() {
        let hole = layout.holes.get(&contact.socket).ok_or_else(|| {
            format!(
                "As wired · {} occupies missing hole {}",
                contact.label(),
                contact.socket
            )
        })?;
        if !sockets.insert(&contact.socket) {
            return Err(format!("Two contacts occupy {}", contact.socket));
        }
        seated.insert((&contact.part, &contact.pin, &contact.socket, &hole.group));
    }
    let sheet = circuit::sheet(session)?;
    let actual = sheet.realized(&groups(&layout, &contacts));
    if !actual.unknown.is_empty() {
        return Err(format!(
            "As wired · unresolved leads · {}",
            actual.unknown.join(" · ")
        ));
    }
    let differences = lince_ecad::kicad::circuit::compare(&sheet.intended(), &actual.groups);
    if let Some(d) = differences.first() {
        let name = |pin| sheet.label(pin).unwrap_or_else(|| "sheet port".into());
        let what = if !d.seated {
            "is in no hole".to_string()
        } else if let Some(pin) = d.joined.first() {
            format!("also touches {}", name(pin))
        } else if let Some(pin) = d.left.first() {
            format!("misses {}", name(pin))
        } else {
            "has different contacts".into()
        };
        return Err(format!(
            "As wired · {} {what} · {} terminal(s) differ. Inspect the jumper ends before comparing the timer.",
            name(&d.pin),
            differences.len()
        ));
    }
    let digest = sha256_hex(
        &serde_json::to_vec(&("lamp-contacts/1", &layout.board, &seated, &jumpers, &layout.bridges))
            .map_err(|e| e.to_string())?,
    );
    Ok((
        live::with_partition(drawn, Which::AsWired, actual.groups),
        digest,
    ))
}

/// A clock can run for many frames between project edits. Re-read the
/// electrical inputs once per edited generation, never once per edge.
/// A failed read holds the old phase through repairs until a new review.
#[derive(Default)]
pub(super) struct Guard {
    generation: Option<u64>,
    fault: Option<String>,
}

impl super::Lamps {
    pub(super) fn physical(&self) -> bool {
        self.source
            .as_ref()
            .is_some_and(|s| s.which != Which::AsDrawn)
    }
    pub(super) fn fresh(&self) -> Result<(), String> {
        if let Some(why) = &self.guard.fault {
            Err(why.clone())
        } else {
            Ok(())
        }
    }
    pub(super) fn observe(&mut self, s: &Session) -> Result<(), String> {
        if !self.physical() {
            return Ok(());
        }
        self.fresh()?;
        let generation = s.generation().0;
        if self.guard.generation != Some(generation) {
            self.guard.generation = Some(generation);
            let source = self.source.as_ref().unwrap();
            if let Err(why) = source
                .current(s)
                .and_then(|_| super::revision::current_strips(s, self))
            {
                let why = format!(
                    "{} lamp inputs changed · {why} · Review circuit revision to compare again",
                    source.which
                );
                self.guard.fault = Some(why.clone());
                self.review = None;
                return Err(why);
            }
        }
        Ok(())
    }
    pub(crate) fn require_timer(&self, index: Option<usize>) -> Result<(), String> {
        self.fresh()?;
        if self.physical() && self.basis_at(index).is_none() {
            let which = self.source.as_ref().unwrap().which;
            let for_copy =
                index.map_or_else(|| "new placements".into(), |i| format!("copy {}", i + 1));
            return Err(format!(
                "{which} needs its own accepted comparison for {for_copy}. Compare behaviors and Accept comparison first."
            ));
        }
        Ok(())
    }
}
