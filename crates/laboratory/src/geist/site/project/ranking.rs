//! A learned or scripted score can reorder admissible offers only. A
//! recommendation has exactly the same publication path as manual selection.
use super::{Digest, Outcome, Receipt, digest};
use crate::geist::control::model::Model;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum Columns {
    /// rise m, ponding m, residue kg, haul kg·m, sun h, has sun estimate
    LayoutV1,
    /// cost in minor units, cut m³, duration s, haul kg·m, sun h, on frontier
    ConstructionV1,
}

impl Columns {
    pub fn names(self) -> [&'static str; 6] {
        match self {
            Self::LayoutV1 => ["rise_m", "ponding_m", "residue_kg", "haul_kg_m", "hours", "has_hours"],
            Self::ConstructionV1 => ["cost_minor", "cut_m3", "duration_s", "haul_kg_m", "garden_hours", "on_frontier"],
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rank {
    pub step: u64,
    pub columns: Columns,
    /// The lowest finite scalar wins. Ties preserve deterministic search order.
    pub model: Model,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RankedChoice {
    pub index: usize,
    pub choice: Digest,
    pub values: [f64; 6],
    pub score: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Ranking {
    pub step: u64,
    pub source: Digest,
    pub model: Digest,
    pub columns: Columns,
    pub baseline: Option<Digest>,
    pub recommendation: Option<Digest>,
    pub scores: Vec<RankedChoice>,
}

impl Rank {
    pub(super) fn rank(
        self, revision: u64, after: &BTreeSet<u64>, receipts: &[Receipt], stop: &dyn Fn() -> bool,
    ) -> Result<Ranking, String> {
        let source = receipts.iter()
            .find(|r| r.step == self.step && r.revision == revision && after.contains(&r.step))
            .ok_or("Rank the current planning step as an explicit dependency")?;
        let mut scores = vec![];
        let mut add = |choice, values| {
            scores.push(RankedChoice { index: scores.len(), choice, values, score: 0. });
        };
        let flag = |v: bool| f64::from(u8::from(v));
        match (&source.outcome, self.columns) {
            (Outcome::Construction(c), Columns::ConstructionV1) if c.selected.is_none() => {
                let frontier: BTreeSet<_> = c.frontier.iter().copied().collect();
                for (i, option) in c.alternatives.iter().enumerate() {
                    add(option.choice, [
                        option.cost_minor as f64, option.cut_m3, option.duration_s as f64,
                        option.haul_kg_m, option.garden_hours, flag(frontier.contains(&i)),
                    ]);
                }
            }
            (Outcome::Plan(p), Columns::LayoutV1) if p.installed.is_none() => {
                for layout in &p.candidates {
                    add(layout.choice, [
                        layout.rise_m, layout.ponding_m, layout.residue_g as f64 * 0.001,
                        layout.haul_g_m * 0.001, layout.hours.unwrap_or(0.), flag(layout.hours.is_some()),
                    ]);
                }
            }
            _ => return Err("Use the matching column layout on an unselected planning step".into()),
        }
        let baseline = scores.first().map(|s| s.choice);
        self.model.verify_import()?;
        let mut model = self.model.prepare()?;
        let cost = model.requirements();
        if model.shape() != (6, 1) || cost.registers != 0 || cost.period_ns.is_some()
            || cost.work.saturating_mul(scores.len()) > 256 << 20
        {
            return Err("Choose a bounded, stateless six-input planning score".into());
        }
        for item in &mut scores {
            if stop() {
                return Err("Planning score cancelled".into());
            }
            model.infer(&item.values, std::slice::from_mut(&mut item.score))?;
            if !item.score.is_finite() {
                return Err("Planning score must be finite".into());
            }
            if item.score == 0. {
                item.score = 0.;
            }
        }
        scores.sort_by(|a, b| a.score.total_cmp(&b.score).then(a.index.cmp(&b.index)));
        Ok(Ranking {
            step: self.step, source: digest(source)?, columns: self.columns,
            model: digest(&self.model)?, baseline, recommendation: scores.first().map(|s| s.choice),
            scores,
        })
    }
}
