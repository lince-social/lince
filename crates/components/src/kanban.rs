//! The Kanban board (`05e` §12).
//!
//! The board is a source Area that spawns the task cards, with seven column Areas inside it, owned
//! by the Stage. Each column's entry rule sets its quantity and asserts its concept, its leaving
//! rule sets quantity 0 and retracts the concept; Dynamics applies them when a card is dropped,
//! as one ordinary Record edit. Column counts are values derived from the query's membership:
//! they change when a row moves between columns and at no other time.

use crate::card::{self, MUTED};
use crate::protein::{protein_area, ProteinDef};
use lince_content::bus::{SubId, Value};
use lince_content::place::{AreaDef, SpawnMode};
use lince_content::reactive::RtExt;
use lince_content::rows::{Action, NodeKind, Role, Semantics};
use lince_content::style::{rgba, LayoutStyle, Sizing, Visual};
use lince_content::vocab::{AreaRules, Decimal, QuantityOp, Rule};
use lince_content::world::{Builder, World};
use std::rc::Rc;

/// The seven columns: title, quantity, concept (`05e` §12).
pub const COLUMNS: [(&str, i64, &str); 7] = [("Backlog", 0, "backlog"), ("Todo", -1, "todo"), ("Next", -2, "next"), ("WIP", -3, "wip"), ("Review", -4, "review"), ("Done", 1, "done"), ("Documented", 2, "documented")];

#[derive(Clone, Debug, PartialEq)]
pub struct KanbanDef {
    pub sub: SubId,
    pub query: std::sync::Arc<str>,
}

/// The entry and leaving rules of a column.
pub fn column_rules(quantity: i64, concept: &str) -> AreaRules {
    AreaRules {
        entry: Some(Rule { quantity: Some(QuantityOp::Set(Decimal::int(quantity))), assert: vec![concept.into()], ..Default::default() }),
        leaving: Some(Rule { quantity: Some(QuantityOp::Set(Decimal::int(0))), retract: vec![concept.into()], ..Default::default() }),
        enabled: true,
        filter: None,
    }
}

/// The builder of a Kanban item.
pub fn kanban(def: KanbanDef) -> Builder {
    Rc::new(move |w: &mut World, item, root| {
        let sub = def.sub;
        let q = w.schema.id("quantity");
        let board = w.node(root, NodeKind::Box, LayoutStyle::row().w(Sizing::Fill(1.0)).h(Sizing::Fill(1.0)).gap(8.0).pad(8.0), Visual { fill: rgba(232, 236, 244, 255), radius: 10.0, ..Visual::NONE });
        // The cards first: one live query, spawned into the matching column Areas. It opens the
        // subscription the column counts read.
        let mut p = ProteinDef::new("Tasks", &def.query, sub);
        p.spawn = SpawnMode::InAreas { areas: Vec::new() };
        p.columns = 1;
        let cards = protein_area(p);
        let src = w.node(board, NodeKind::Box, LayoutStyle::column().w(Sizing::Fixed(0.0)).h(Sizing::Fixed(0.0)).clip(), Visual::NONE);
        cards(w, item, src);
        // The column Areas: 680 × 640 each, side by side (`05e` §12).
        let defs: Vec<AreaDef> = (0..COLUMNS.len()).map(|k| AreaDef { key: k as u32 + 1, rect: [8.0 + k as f32 * 688.0, 48.0, 680.0, 640.0], sort: None, attract: true }).collect();
        w.areas(item, defs);
        // Rules go to Dynamics once the Stage has named the Areas.
        w.effect(move |w| {
            let _ = w.placed_signal();
            for (k, &(_, qty, concept)) in COLUMNS.iter().enumerate() {
                w.untrack(|w| w.set_area_rules(item, k as u32 + 1, Some(column_rules(qty, concept))));
            }
        });
        for &(title, qty, concept) in COLUMNS.iter() {
            let col = w.node(board, NodeKind::Box, LayoutStyle::column().w(Sizing::Fill(1.0)).h(Sizing::Fit).gap(4.0).pad(6.0), Visual { fill: rgba(246, 247, 250, 255), radius: 6.0, ..Visual::NONE });
            let head = w.node(col, NodeKind::Box, LayoutStyle::row().w(Sizing::Fill(1.0)).gap(6.0), Visual::NONE);
            w.label(head, LayoutStyle::default(), card::text(14.0, card::INK), title);
            // The count: derived from membership; recomputed only when a member's quantity or the
            // membership changes.
            let count = w.memo(move |w| {
                let keys = w.sub_keys(sub);
                let recs = w.store.subs.get(&sub).map(|s| s.records.clone()).unwrap_or_default();
                keys.iter().filter(|k| q.is_some_and(|q| w.cell(recs.get(k).copied().unwrap_or(**k), q) == Value::Int(qty))).count()
            });
            let c = w.bound_label(head, LayoutStyle::default(), card::text(12.0, MUTED), move |w| w.read(count).to_string().into());
            w.semantics(c, Semantics { role: Role::Label, name: Some(format!("{title} count").into()), ..Default::default() });
            let add = w.label(head, LayoutStyle::default().pad(2.0), card::text(12.0, card::ACCENT), "+");
            let concept_s: std::sync::Arc<str> = concept.into();
            w.on_click(add, Action::Fn(Rc::new(move |w: &mut World, _| {
                // A blank Record in this column: its quantity, and its concept.
                let mut values = Vec::new();
                if let Some(q) = q {
                    values.push((q, Value::Int(qty)));
                }
                if let Some(c) = w.schema.id("concept") {
                    values.push((c, Value::Text(concept_s.clone())));
                }
                w.create_record(values);
            })));
            w.semantics(add, Semantics { role: Role::Button, name: Some(format!("Add a task to {title}").into()), ..Default::default() });
        }
    })
}
