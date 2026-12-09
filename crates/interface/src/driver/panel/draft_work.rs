//! The Draft work page (stage 106, Workspace 13.T05, D11.7, D13.11): fixture B50's door set taken
//! off exactly (stage 063) and bound to its installation recipe, each item a draft Need or task
//! (`crate::operations::drafts`). "Add a panel" places one more door panel: a refresh derives
//! again only the panel's items and the draft difference shows. "Override paint to 2 L" sets a
//! manual amount that the refresh keeps. The refresh begun on the old takeoff is held back as a
//! late result: "Deliver the late result" is refused and changes nothing. "Accept brackets"
//! accepts one draft, which no refresh rewrites.
use std::{cell::RefCell, rc::Rc};

use lince_content::{
    reactive::{RtExt, Signal},
    rows::NodeIdx,
    world::World,
};
use lince_controls::look;
use lince_incremental::counts::exact::{self, DoorSet};
use lince_incremental::counts::{Pick, Recipe as TakeoffRecipe, Takeoff};
use lince_scene::doc::DocOp;
use lince_scene::ids::SlotId;

use crate::operations::drafts::{
    self, Applied, BRACKETS, Draft, Drafts, Kind, PAINT, Refresh, signed,
};
use crate::operations::quantity::{Q, trimmed};

pub const TITLE: &str = "Draft work";

pub struct Bench {
    set: DoorSet,
    takeoff: Takeoff,
    drafts: Option<Drafts>,
    /// A refresh begun on an older takeoff, not yet delivered.
    late: Option<Refresh>,
    added: Vec<DocOp>,
    last: Option<Applied>,
    status: String,
}

impl Default for Bench {
    fn default() -> Self {
        let set = exact::door_set();
        let drafts = drafts::door_set_recipe(set.panel, set.bracket, set.handle).map(Drafts::new);
        let mut bench = Self {
            set,
            takeoff: Takeoff::new(TakeoffRecipe::parts()),
            drafts,
            late: None,
            added: Vec::new(),
            last: None,
            status: String::new(),
        };
        if bench.drafts.is_none() {
            bench.status = "The recipe left its exact range.".into();
        }
        bench.refresh();
        bench
    }
}

impl Bench {
    /// Takes the door set off again and begins a refresh from it.
    fn begin(&mut self) -> Option<Refresh> {
        if let Err(e) =
            self.takeoff
                .sync_exact(&self.set.doc, &Pick::Everything, &super::takeoff::kernel)
        {
            self.status = format!("The door set could not be taken off: {e}");
            return None;
        }
        let table = self.takeoff.table();
        self.drafts.as_mut().map(|d| d.begin(&table))
    }

    fn deliver(&mut self, refresh: Refresh) {
        let Some(drafts) = self.drafts.as_mut() else {
            return;
        };
        match drafts.apply(refresh) {
            Ok(applied) => self.last = Some(applied),
            Err(why) => self.status = format!("Refused: {why}; nothing changed."),
        }
    }

    fn refresh(&mut self) {
        if let Some(refresh) = self.begin() {
            self.deliver(refresh);
        }
    }

    fn add_panel(&mut self) {
        // The refresh in flight on the old takeoff when the panel is added.
        let late = self.begin();
        let x = self.set.panels.len().saturating_add(self.added.len()) as f64;
        let op = DocOp::Place {
            slot: SlotId::generate(),
            placement: exact::panel_placement(self.set.panel, x),
        };
        match op.apply(&mut self.set.doc) {
            Ok(inverse) => {
                self.added.push(inverse);
                self.status = "Added one door panel.".into();
                self.refresh();
                self.late = late;
            }
            Err(e) => self.status = format!("The panel was not added: {e}"),
        }
    }

    fn undo_add(&mut self) {
        let Some(inverse) = self.added.pop() else {
            self.status = "No added panel to undo.".into();
            return;
        };
        if let (Some(late), Some(drafts)) = (self.late.take(), self.drafts.as_mut()) {
            drafts.cancel(&late);
        }
        match inverse.apply(&mut self.set.doc) {
            Ok(_) => {
                self.status = "Removed the added panel.".into();
                self.refresh();
            }
            Err(e) => self.status = format!("The undo did not apply: {e}"),
        }
    }

    fn deliver_late(&mut self) {
        match self.late.take() {
            Some(late) => {
                let generation = late.generation();
                let source: String = late.source().to_hex().chars().take(12).collect();
                self.status = format!("Delivered the late refresh {generation} of {source}.");
                self.deliver(late);
            }
            None => self.status = "No late result is waiting.".into(),
        }
    }

    fn override_paint(&mut self) {
        if let Some(drafts) = self.drafts.as_mut() {
            self.status = match drafts.set_override(PAINT, Q::int(2), "whole litres") {
                Ok(()) => "Paint set to 2 L by hand.".into(),
                Err(e) => format!("Not overridden: {e}"),
            };
        }
    }

    fn accept_brackets(&mut self) {
        if let Some(drafts) = self.drafts.as_mut() {
            self.status = match drafts.accept(BRACKETS) {
                Ok(amount) => format!("Accepted the brackets at {}.", trimmed(amount.fixed(3))),
                Err(e) => format!("Not accepted: {e}"),
            };
        }
    }

    fn summary(&self) -> String {
        let Some(drafts) = self.drafts.as_ref() else {
            return format!("{TITLE} · no recipe");
        };
        let recipe = drafts.recipe();
        let source = drafts.source().map_or_else(
            || "none".to_owned(),
            |d| d.to_hex().chars().take(12).collect(),
        );
        let mut text = format!(
            "{TITLE} · {} r{} · source revision {source} · draft revision {} · {} drafts",
            recipe.name,
            recipe.revision,
            drafts.revision(),
            drafts.drafts().len()
        );
        if let Some(a) = &self.last {
            text.push_str(&format!(
                " · refresh {}: {} of {} items derived again, {} added, {} changed, {} held",
                a.generation,
                a.evaluated,
                recipe.items.len(),
                a.added.len(),
                a.changed.len(),
                a.held.len()
            ));
        }
        text
    }

    fn line(&self, index: usize, draft: &Draft) -> String {
        let Some(item) = self
            .drafts
            .as_ref()
            .and_then(|d| d.recipe().items.get(index))
        else {
            return String::new();
        };
        let kind = match item.kind {
            Kind::Need => "Need",
            Kind::Task => "Task",
        };
        let show = |q: Q| format!("{} {}", signed(item.kind, q), item.unit);
        let derived = match &draft.derived {
            Ok(q) => show(*q),
            Err(why) => format!("missing: {why}"),
        };
        let amount = match (draft.accepted, &draft.manual) {
            (Some(q), _) => format!("{} · accepted (derived {derived})", show(q)),
            (None, Some(m)) => {
                let stale = if draft.stale_override() {
                    ", source moved"
                } else {
                    ""
                };
                format!("{} · manual (derived {derived}{stale})", show(m.amount))
            }
            (None, None) => format!("{derived} · derived"),
        };
        let definition = self
            .set
            .doc
            .definitions
            .get(&item.definition)
            .map_or_else(|| "?".to_owned(), |d| d.name.to_string());
        let mut text = format!(
            "{kind} {} · {amount} · {} of {definition} × {} · at draft revision {} from {}",
            item.name,
            item.basis.name(),
            trimmed(item.per.fixed(3)),
            draft.revision,
            draft.source.to_hex().chars().take(12).collect::<String>()
        );
        if !draft.note.is_empty() {
            text.push_str(&format!(" · note: {}", draft.note));
        }
        text
    }
}

pub fn show(w: &mut World, body: NodeIdx, b: &Rc<RefCell<Bench>>, changed: Signal<u64>) {
    let s = b.borrow();
    look::label(w, body, look::TITLE, look::INK, TITLE);
    look::paragraph(w, body, look::BODY, look::INK, &s.summary());
    if !s.status.is_empty() {
        look::paragraph(w, body, look::SMALL, look::INK, &s.status);
    }
    let row = look::wrap_row(w, body);
    for label in [
        "Add a panel",
        "Undo add",
        "Override paint to 2 L",
        "Deliver the late result",
        "Accept brackets",
    ] {
        let b = b.clone();
        look::button(w, row, label, move |w| {
            {
                let mut s = b.borrow_mut();
                match label {
                    "Add a panel" => s.add_panel(),
                    "Undo add" => s.undo_add(),
                    "Override paint to 2 L" => s.override_paint(),
                    "Deliver the late result" => s.deliver_late(),
                    _ => s.accept_brackets(),
                }
            }
            let n = w.get(changed);
            w.set(changed, n.wrapping_add(1));
        });
    }
    if let Some(drafts) = s.drafts.as_ref() {
        for (index, draft) in drafts.drafts() {
            look::label(w, body, look::BODY, look::INK, &s.line(*index, draft));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The door set's item that hangs the panels.
    const HANG: usize = 0;

    fn line(b: &Bench, index: usize) -> String {
        let drafts = b.drafts.as_ref().expect("the recipe");
        b.line(index, &drafts.drafts()[&index])
    }

    #[test]
    fn a_panel_added_refreshes_its_drafts_and_the_late_result_is_refused() {
        let mut b = Bench::default();
        assert!(b.status.is_empty(), "{}", b.status);
        assert!(line(&b, HANG).starts_with("Task Hang door panels · 3 h · derived"));
        assert!(line(&b, PAINT).starts_with("Need Paint · -1.608 L · derived"));
        b.override_paint();
        assert!(line(&b, PAINT).starts_with("Need Paint · -2 L · manual (derived -1.608 L)"));
        b.add_panel();
        assert!(line(&b, HANG).starts_with("Task Hang door panels · 3.75 h · derived"));
        assert!(
            line(&b, PAINT)
                .starts_with("Need Paint · -2 L · manual (derived -2.01 L, source moved)")
        );
        assert!(
            b.summary()
                .contains("2 of 5 items derived again, 0 added, 2 changed")
        );
        let before = line(&b, HANG);
        b.deliver_late();
        assert_eq!(
            b.status,
            "Refused: refresh 2 is superseded by refresh 3; nothing changed."
        );
        assert_eq!(line(&b, HANG), before);
        b.accept_brackets();
        assert!(line(&b, BRACKETS).starts_with("Need Mounting brackets · -8 ea · accepted"));
        b.undo_add();
        assert!(line(&b, HANG).starts_with("Task Hang door panels · 3 h"));
    }
}
