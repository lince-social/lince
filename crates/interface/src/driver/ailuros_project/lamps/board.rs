//! A board revision is part of the timing inputs. Only a complete pad
//! partition earns a routed comparison. Opens can still be studied with
//! ideal sheet connections, with the missing copper reported alongside it.
use crate::driver::experiment::selected::Terminal;
use lince_ailuros_project::session::Session;
use lince_ecad::kicad::{
    board::{BoardFile, PadRef},
    sheet::PinId,
};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Board {
    pub path: String,
    pub digest: String,
    pub pads: usize,
    pub open: usize,
}

impl Board {
    pub fn read(session: &Session, groups: &[&[Terminal]; 5]) -> Result<Option<Self>, String> {
        let boards: Vec<_> = session
            .sources()
            .iter()
            .filter(|(p, _)| p.starts_with("electronics/") && p.ends_with(".kicad_pcb"))
            .collect();
        let [(path, source)] = boards.as_slice() else {
            return if boards.is_empty() {
                Ok(None)
            } else {
                Err("Choose a project with one lamp board. Multiple boards make the pad assignment ambiguous.".into())
            };
        };
        let file = BoardFile::parse(path.trim_start_matches("electronics/"), &source.bytes)?;
        let sheet = super::super::circuit::sheet(session)?;
        let mapped = sheet.pins_on(&file)?;
        let mut pads = BTreeMap::new();
        let mut labels = BTreeMap::new();
        for (net, pins) in groups.iter().enumerate() {
            for pin in *pins {
                let key = PinId {
                    path: pin.path.clone(),
                    symbol: pin.symbol.clone(),
                    number: pin.pin.clone(),
                };
                let pad = mapped.pad(&key).cloned().ok_or_else(|| {
                    format!(
                        "Lamp pin {}.{} has no unique pad on {path}",
                        pin.symbol, pin.pin
                    )
                })?;
                if mapped.pin(&pad) != Some(&key)
                    || pads.insert(pad.clone(), net).is_some()
                {
                    return Err("Two lamp terminals use the same physical pad".into());
                }
                let label = file
                    .placement(&pad.footprint)
                    .and_then(|p| p.nets.get(&pad.pad))
                    .filter(|s| !s.trim().is_empty())
                    .ok_or(
                        "A lamp pad has no assigned net. Update the board from its sheet first.",
                    )?;
                if labels
                    .insert(net, label)
                    .is_some_and(|other| other != label)
                {
                    return Err(
                        "The board splits a lamp net. Review sheet changes before comparing."
                            .into(),
                    );
                }
            }
        }
        if labels.values().copied().collect::<BTreeSet<_>>().len() != groups.len() {
            return Err("The board net assignments merge distinct lamp nets".into());
        }
        let copper = file
            .islands()?
            .into_iter()
            .map(|island| island.pads)
            .collect::<Vec<_>>();
        let open = partition(&pads, &copper)?;
        Ok(Some(Self {
            path: path.to_string(),
            digest: source.digest.clone(),
            pads: pads.len(),
            open,
        }))
    }
    pub fn mode(&self) -> String {
        if self.open == 0 {
            format!(
                "routed connectivity · {} pads · ideal copper resistance",
                self.pads
            )
        } else {
            format!(
                "ideal connections only · {} pads · {} open net(s) · routing unverified",
                self.pads, self.open
            )
        }
    }
}

fn partition(pads: &BTreeMap<PadRef, usize>, copper: &[BTreeSet<PadRef>]) -> Result<usize, String> {
    let mut island_of = BTreeMap::new();
    for (index, joined) in copper.iter().enumerate() {
        let nets: BTreeSet<_> = joined.iter().filter_map(|p| pads.get(p)).collect();
        if nets.len() > 1 {
            return Err("Copper shorts two lamp nets. Inspect the board before comparing.".into());
        }
        if !nets.is_empty() && joined.iter().any(|p| !pads.contains_key(p)) {
            return Err(
                "The routed lamp has a connection to a pad outside the compared circuit".into(),
            );
        }
        for pad in joined {
            if island_of.insert(pad, index).is_some() && pads.contains_key(pad) {
                return Err("A lamp pad has ambiguous physical connectivity".into());
            }
        }
    }
    let mut first = BTreeMap::new();
    let mut open = BTreeSet::new();
    for (pad, net) in pads {
        match island_of.get(pad) {
            Some(island)
                if first
                    .insert(net, *island)
                    .is_none_or(|earlier| earlier == *island) =>
            {
                ()
            }
            _ => {
                open.insert(net);
            }
        }
    }
    Ok(open.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn routed_claim_requires_the_same_partition() {
        let pad = |s: &str| PadRef {
            footprint: "lamp".into(),
            pad: s.into(),
        };
        let pins = BTreeMap::from([(pad("1"), 0), (pad("2"), 1), (pad("3"), 0)]);
        let join = |pins: &[&str]| pins.iter().map(|s| pad(s)).collect();
        assert_eq!(
            partition(&pins, &[join(&["1", "3"]), join(&["2"])]).unwrap(),
            0
        );
        assert_eq!(
            partition(&pins, &[join(&["1"]), join(&["3"]), join(&["2"])]).unwrap(),
            1
        );
        assert!(partition(&pins, &[join(&["1", "2"]), join(&["3"])]).is_err());
        assert!(partition(&pins, &[join(&["1", "4"])]).is_err());
    }
}
