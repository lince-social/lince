//! Need and Contribution drafts for a quoted batch. Each amount stays
//! linked to one work source and unit. An offer is never a stock receipt.
use super::{Kind, Q, signed};
use crate::operations::plan::Proposals;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Ord, PartialOrd)]
#[serde(rename_all = "lowercase")]
pub enum Unit {
    Piece,
    Minute,
}
impl Unit {
    fn word(self) -> &'static str {
        match self {
            Self::Piece => "ea",
            Self::Minute => "min",
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Contribution {
    pub by: String,
    pub amount: u64,
    pub offer: String,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Need {
    pub object: String,
    pub target: u64,
    pub available: u64,
    pub record: Option<String>,
    pub proposals: BTreeMap<String, Contribution>,
}
impl Need {
    pub fn short(&self) -> u64 {
        self.target.saturating_sub(self.available)
    }
    fn open(&self) -> Result<u64, String> {
        self.proposals.values().try_fold(self.short(), |left, c| {
            if c.amount == 0 || c.by.trim().is_empty() || c.offer.trim().is_empty() {
                return Err(
                    "Name a contributor, proposed terms and a positive contribution.".to_owned(),
                );
            }
            left.checked_sub(c.amount)
                .ok_or("Contributions exceed the open Need.".into())
        })
    }
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Work {
    pub source: String,
    pub needs: BTreeMap<Unit, Need>,
}
impl Work {
    pub fn takeoff(
        source: String,
        part: String,
        stock: (u64, u64),
        process: String,
        minutes: (u64, u64),
    ) -> Self {
        let need = |object, (target, available)| Need {
            object,
            target,
            available,
            record: None,
            proposals: BTreeMap::new(),
        };
        Self {
            source,
            needs: BTreeMap::from([
                (Unit::Piece, need(part, stock)),
                (Unit::Minute, need(process, minutes)),
            ]),
        }
    }
    pub fn link(&mut self, unit: Unit, record: Option<String>) -> Result<(), String> {
        if record.as_ref().is_some_and(|id| {
            id.trim().is_empty() || id.len() > 200 || id.chars().any(char::is_control)
        }) {
            return Err("Identify the Need Record.".into());
        }
        let n = self.needs.get_mut(&unit).ok_or("No Need of that unit.")?;
        if n.short() == 0 {
            return Err("No shortage to link.".into());
        }
        if n.record != record && !n.proposals.is_empty() {
            return Err("Withdraw outstanding proposals before changing the Need Record.".into());
        }
        n.record = record;
        Ok(())
    }
    pub fn propose(&mut self, unit: Unit, id: String, c: Contribution) -> Result<(), String> {
        let line = self.needs.get_mut(&unit).ok_or("No matching Need.")?;
        if id.trim().is_empty() || line.proposals.contains_key(&id) {
            return Err("Use a new proposal name.".into());
        }
        if c.amount == 0
            || c.amount > line.open()?
            || c.by.trim().is_empty()
            || c.offer.trim().is_empty()
        {
            return Err("Give the contributor and terms, and stay within the open Need.".into());
        }
        line.proposals.insert(id, c);
        Ok(())
    }
    pub fn same_takeoff(&self, other: &Self) -> bool {
        self.source == other.source
            && self.needs.len() == other.needs.len()
            && self.needs.iter().all(|(k, n)| {
                other.needs.get(k).is_some_and(|m| {
                    (&m.object, m.target, m.available) == (&n.object, n.target, n.available)
                })
            })
    }
    pub fn describe(&self) -> Result<Vec<String>, String> {
        let mut sink = Proposals::default();
        for (&unit, need) in &self.needs {
            let q = |v: u64| Q::int(v.into());
            let open = need.open()?;
            let measure = unit.word();
            if unit == Unit::Minute {
                let hours = q(need.target)
                    .over(Q::int(60))
                    .ok_or("Labor duration overflow.")?;
                sink.propose(format!("Task {} · {} hours", need.object, hours.fixed(3)));
            }
            if need.short() == 0 {
                sink.propose(format!(
                    "{} · {} {measure} available for {} required",
                    need.object, need.available, need.target
                ));
                continue;
            }
            let id = need.record.as_deref().unwrap_or("local draft");
            sink.propose(format!(
                "Need {} · {} {measure} · {id} · {open} {measure} without an offer",
                need.object,
                signed(Kind::Need, q(need.short()))
            ));
            for (key, c) in &need.proposals {
                sink.propose(format!(
                    "Proposed Contribution {key} · {} · +{} {measure} for {id} · {}",
                    c.by, c.amount, c.offer
                ));
            }
        }
        Ok(sink.all().iter().map(|p| p.text.clone()).collect())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shortage_proposals_do_not_change_on_hand() {
        let mut w = Work::takeoff("rev".into(), "rod".into(), (20, 11), "cut".into(), (60, 45));
        let offer = |n| Contribution {
            amount: n,
            by: "second shop".into(),
            offer: "Thursday".into(),
        };
        w.propose(Unit::Minute, "first".into(), offer(10)).unwrap();
        assert!(w.propose(Unit::Minute, "second".into(), offer(6)).is_err());
        let text = w.describe().unwrap().join("\n");
        assert!(
            text.contains("-9 ea") && text.contains("-15 min") && text.contains("5 min without")
        );
        assert_eq!(w.needs[&Unit::Minute].available, 45);
        assert_eq!(w.needs[&Unit::Piece].short(), 9);
    }
}
