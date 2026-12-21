//! Variant-specific occurrence planning. A request for supplies can
//! expand an occurrence but cannot replace its authoritative quantity.
//! The same expansion drives the recipient list and work estimates.
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Origin {
    Purchased,
    Fabricated,
    Recovered,
    Programmed,
}
impl Origin {
    pub fn parse(s: &str) -> Result<Self, String> {
        match s {
            "purchased" => Ok(Self::Purchased),
            "fabricated" => Ok(Self::Fabricated),
            "recovered" => Ok(Self::Recovered),
            "programmed" => Ok(Self::Programmed),
            _ => Err("Use purchased, fabricated, recovered or programmed.".into()),
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Purchased => "purchased",
            Self::Fabricated => "fabricated",
            Self::Recovered => "recovered",
            Self::Programmed => "programmed",
        }
    }
}
fn word(s: &str) -> bool {
    s.trim() == s && !s.is_empty() && s.len() <= 512 && !s.chars().any(char::is_control)
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Position {
    pub id: String,
    pub label: String,
    pub part: String,
    pub class: String,
    pub fitted: bool,
    /// The population choice shared by all instances of a single board layout.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub population: Option<String>,
}
impl Position {
    pub fn choice(&self) -> &str {
        self.population.as_deref().unwrap_or(&self.id)
    }
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Extra {
    pub anchor: String,
    pub supply: String,
    pub per: u32,
    pub spare: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Offer {
    pub origin: Origin,
    pub process: String,
    pub sku: String,
    pub cents: u64,
    pub stock: u32,
    pub yield_bp: u16,
    pub lead_days: u32,
    pub approval: String,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Estimate {
    pub gross: u64,
    pub shortage: u64,
    pub cost: u64,
}
impl Offer {
    pub fn estimate(&self, net: u64) -> Result<Estimate, String> {
        if !word(&self.sku)
            || !word(&self.process)
            || (!self.approval.is_empty() && !word(&self.approval))
            || !(1..=10_000).contains(&self.yield_bp)
        {
            return Err("Give an order identity, process and yield in 1 to 10000 basis points. Leave approval blank for a candidate.".into());
        }
        // Stock is unprocessed input at this offer's stated yield.
        let gross = net
            .checked_mul(10000)
            .ok_or("Quantity overflow.")?
            .div_ceil(u64::from(self.yield_bp));
        let shortage = gross.saturating_sub(self.stock.into());
        let cost = gross
            .checked_mul(self.cents)
            .ok_or("Extended price exceeds the planning range.")?;
        Ok(Estimate {
            gross,
            shortage,
            cost,
        })
    }
}
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Options {
    pub offers: BTreeMap<String, Offer>,
    pub chosen: Option<String>,
    pub decision: Option<String>,
}
impl Options {
    pub fn selected(&self) -> Result<(&str, &Offer), String> {
        let name = self.chosen.as_deref().ok_or("No process chosen.")?;
        let option = self
            .offers
            .get(name)
            .filter(|v| !v.approval.is_empty())
            .ok_or("An approved option is required.")?;
        Ok((name, option))
    }
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Variant {
    pub target: String,
    pub board: Option<String>,
    pub copies: u32,
    pub omit: BTreeSet<String>,
    pub extras: BTreeMap<String, Extra>,
    pub choices: BTreeMap<String, Options>,
}
impl Variant {
    pub fn new(target: &str, board: Option<String>, copies: u32) -> Self {
        Self {
            target: target.to_owned(),
            board,
            copies,
            omit: BTreeSet::new(),
            extras: BTreeMap::new(),
            choices: BTreeMap::new(),
        }
    }
    pub fn expand(&self, positions: &[Position]) -> Result<Bill, String> {
        if !(1..=1_000_000).contains(&self.copies)
            || positions.is_empty()
            || positions.len() > 100_000
            || self.extras.len() > 1000
            || self.choices.len() > 100_000
        {
            return Err("Choose a nonempty design and a batch of 1 to 1,000,000.".into());
        }
        let mut ids = BTreeSet::new();
        let mut selectable = BTreeSet::new();
        let mut lines = BTreeMap::<String, Line>::new();
        let mut skipped = vec![];
        for p in positions {
            if !word(&p.id) || !word(&p.label) || !word(&p.class) || !ids.insert(p.id.clone()) {
                return Err(format!("Missing or duplicate position {}.", p.id));
            }
            if p.fitted && p.class == "component" {
                selectable.insert(p.choice().to_owned());
            }
            if !p.fitted || self.omit.contains(p.choice()) {
                skipped.push(p.clone());
                continue;
            }
            if !word(&p.part) {
                return Err(format!("Resolve the part for {}.", p.label));
            }
            lines.entry(p.part.clone()).or_default().add(
                &p.id,
                &p.label,
                &p.class,
                u64::from(self.copies),
            )?;
        }
        if !self.omit.is_subset(&selectable) {
            return Err("A formerly omitted position has gone. Revisit the variant.".into());
        }
        let mut derived = Vec::new();
        for (name, e) in &self.extras {
            if !word(name) || !word(&e.supply) || e.per == 0 {
                return Err(
                    "Give a named consumable or spare and a positive allowance per occurrence."
                        .into(),
                );
            }
            let line = lines.get(&e.anchor).ok_or_else(|| {
                format!("{} no longer has a populated anchor · {}.", name, e.anchor)
            })?;
            if line.uses.len() + derived.len() > 100_000 {
                return Err("Too many secondary occurrences.".into());
            }
            for u in &line.uses {
                let id = format!("allowance/{name}/{}", u.id);
                if !ids.insert(id.clone()) {
                    return Err("Duplicate allowance identity.".into());
                }
                derived.push((
                    e,
                    id,
                    format!("{} × {} for {}", name, e.per, u.label),
                    u.count
                        .checked_mul(e.per.into())
                        .ok_or("Allowance overflow.")?,
                ));
            }
        }
        for (e, id, label, count) in derived {
            lines.entry(e.supply.clone()).or_default().add(
                &id,
                &label,
                if e.spare { "spare" } else { "consumable" },
                count,
            )?;
        }
        for (part, c) in &self.choices {
            if !word(part) || c.offers.len() > 128 {
                return Err("Name the part and keep at most 128 alternatives.".into());
            }
            for (name, v) in &c.offers {
                if !word(name) {
                    return Err("Give each alternative an identity.".into());
                }
                v.estimate(lines.get(part).map_or(0, |l| l.count))?;
            }
            if c.chosen.is_some() {
                c.selected()?;
            }
        }
        Ok(Bill { lines, skipped })
    }
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct Line {
    pub uses: Vec<Use>,
    pub count: u64,
}
impl Line {
    fn add(&mut self, id: &str, label: &str, class: &str, count: u64) -> Result<(), String> {
        self.count = self
            .count
            .checked_add(count)
            .ok_or("Too many items in one line.")?;
        self.uses.push(Use {
            id: id.into(),
            label: label.into(),
            class: class.into(),
            count,
        });
        Ok(())
    }
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Use {
    pub id: String,
    pub label: String,
    pub class: String,
    pub count: u64,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Bill {
    pub lines: BTreeMap<String, Line>,
    pub skipped: Vec<Position>,
}
impl Bill {
    /// Count only decisions the workshop can use for this revision. Keep stale
    /// offers visible for comparison, even when a different line is in focus.
    pub fn compare<'a>(
        &self,
        v: &'a Variant,
        filter: Option<&str>,
        selected: impl Fn(&str) -> Result<(&'a str, &'a Offer), String>,
    ) -> Result<String, String> {
        let mut rows = vec![format!(
            "{} · {} sets · {} part lines · {} unpopulated positions",
            v.target,
            v.copies,
            self.lines.len(),
            self.skipped.len()
        )];
        let mut total = 0u64;
        let mut missing = 0;
        let mut reasons = Vec::new();
        for (i, (part, line)) in self.lines.iter().enumerate() {
            let options = v.choices.get(part);
            let choice = options.and_then(|c| c.chosen.as_ref()).and_then(|_| {
                selected(part)
                    .inspect_err(|reason| reasons.push(format!("{part} · {reason}")))
                    .ok()
            });
            if let Some((_, o)) = choice {
                total = total
                    .checked_add(o.estimate(line.count)?.cost)
                    .ok_or("Price overflow.")?;
            } else {
                missing += 1
            }
            if let Some(filter) = filter
                && part != filter
            {
                continue;
            }
            rows.push(format!(
                "#{} · {} × {part} · {}",
                i + 1,
                line.count,
                choice.map_or("process open", |(n, _)| n)
            ));
            rows.extend(
                line.uses
                    .iter()
                    .map(|u| format!("   {} × {} · {} · {}", u.count, u.class, u.label, u.id)),
            );
            if let Some(options) = options {
                for (name, o) in &options.offers {
                    let e = o.estimate(line.count)?;
                    rows.push(format!("   {name} · {} · {} · {} · {} cents each · {} cents extended · {} input · {} stock · {} short · {:.2}% yield · {} days · {}",
                        o.origin.name(),o.process,o.sku,o.cents,e.cost,e.gross,o.stock,e.shortage,f64::from(o.yield_bp)*0.01,o.lead_days,
                        if o.approval.is_empty(){"candidate".into()}else{format!("approved · {}",o.approval)}));
                }
            }
        }
        rows.extend(
            self.skipped
                .iter()
                .map(|p| format!("Unpopulated · {} · {} · {}", p.id, p.label, p.part)),
        );
        rows.push(format!("Selected parts at stated yields · {total} cents · {missing} process decisions open. Preview only."));
        rows.extend(reasons);
        Ok(rows.join("\n"))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn one_layout_population_applies_to_each_assembled_copy() {
        let mut kit = Variant::new("kit", None, 3);
        let positions = ["left", "right"].map(|id| Position {
            id: format!("{id}/board/D1"),
            label: format!("D1 in {id}"),
            part: "red LED".into(),
            class: "component".into(),
            fitted: true,
            population: Some("board/D1".into()),
        });
        let bill = kit.expand(&positions).unwrap();
        assert_eq!(bill.lines["red LED"].count, 6);
        kit.omit.insert("board/D1".into());
        let bill = kit.expand(&positions).unwrap();
        assert!(bill.lines.is_empty());
        assert_eq!(bill.skipped, positions);
        kit.omit.insert("left/board/D1".into());
        assert!(kit.expand(&positions).is_err());
    }

    #[test]
    fn occurrence_yield_preserves_empty_positions_spares_and_consumables() {
        let mut v = Variant::new("kit", None, 2);
        let pos = [1, 2, 3].map(|n| Position {
            id: format!("A/{n}"),
            label: format!("M{n}"),
            part: "bolt".into(),
            class: "fastener".into(),
            fitted: n != 3,
            population: None,
        });
        for (name, spare, supply) in [("loss", true, "bolt"), ("seal", false, "threadlock dose")] {
            v.extras.insert(
                name.into(),
                Extra {
                    anchor: "bolt".into(),
                    supply: supply.into(),
                    per: 1,
                    spare,
                },
            );
        }
        let b = v.expand(&pos).unwrap();
        assert_eq!(b.lines["bolt"].count, 8);
        assert_eq!(b.lines["threadlock dose"].count, 4);
        assert_eq!(b.skipped[0].label, "M3");
        let mut offer = Offer {
            origin: Origin::Purchased,
            process: "buy".into(),
            sku: "M3".into(),
            cents: 15,
            stock: 5,
            yield_bp: 9000,
            lead_days: 4,
            approval: "measured".into(),
        };
        assert_eq!(
            offer.estimate(8).unwrap(),
            Estimate {
                gross: 9,
                shortage: 4,
                cost: 135
            }
        );
        offer.yield_bp = 0;
        assert!(offer.estimate(8).is_err());
        v.omit.insert("missing".into());
        assert!(v.expand(&pos).is_err());
    }
}
