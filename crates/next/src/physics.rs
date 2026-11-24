//! The physics thread for the relation view (`02f` Part 12, `04c` C13; the Dynamics workstream's
//! thread on `lince-wire`'s rings): one world for the shown workspace, a body per card at its
//! placement row, the relation Area's graph layout, the links among the cards.

use std::collections::HashMap;
use std::sync::Arc;
use std::thread::JoinHandle;

use lince_dynamics::{AreaSpec, BodySpec, DynCmd, GraphLayout, Report, Row, WorldSettings};
use lince_wire::{DynamicsEnds, Sender, mailbox};

use crate::e2e::Card;

/// The running physics thread and the program's command ring to it.
pub struct Physics {
    pub join: JoinHandle<Report>,
    pub cmd: Sender<DynCmd>,
}

impl std::fmt::Debug for Physics {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Physics").finish_non_exhaustive()
    }
}

/// Pairs of cards (by index) linked in `links` (uid → the uids it links to), both ends shown
/// (R28).
pub fn link_pairs(cards: &[Card], links: &HashMap<String, Vec<String>>) -> Vec<(u32, u32)> {
    let index: HashMap<&str, u32> = cards.iter().enumerate().map(|(i, c)| (c.uid.as_str(), i as u32)).collect();
    let mut out = Vec::new();
    for (i, card) in cards.iter().enumerate() {
        for other in links.get(&card.uid).map(Vec::as_slice).unwrap_or(&[]) {
            if let Some(&j) = index.get(other.as_str())
                && j != i as u32
            {
                out.push((i as u32, j));
            }
        }
    }
    out
}

/// Starts the physics thread on the wire's Dynamics ends with a second command source for the
/// program, and gives it the relation view: world 0, the Area's graph layout, one body per card
/// (its placement row, centre and natural size), the links between rows.
pub fn start(ends: DynamicsEnds, bodies: &[(Row, [f64; 2], [f32; 2])], links: Vec<(Row, Row)>) -> Physics {
    let mut wired = lince_dynamics::Links::from_wire(ends);
    let (mut cmd, rx) = mailbox::<DynCmd>(4_096, Some(Arc::clone(&wired.wake)));
    wired.sources.push(rx);
    let join = lince_dynamics::spawn(lince_dynamics::Config::default(), wired);
    cmd.send(DynCmd::World { world: 0, settings: WorldSettings { physics: true, ..WorldSettings::default() } });
    let spec = AreaSpec { graph: Some(GraphLayout::default()), ..AreaSpec::rect([0.0, 0.0], [10_000.0, 10_000.0]) };
    cmd.send(DynCmd::SetArea { world: 0, area: 1, spec: Box::new(spec) });
    for &(row, pos, natural) in bodies {
        let body = BodySpec::card(pos[0], pos[1], f64::from(natural[0]), f64::from(natural[1]));
        cmd.send(DynCmd::AddBody { world: 0, row, body });
    }
    cmd.send(DynCmd::SetLinks { world: 0, links: Arc::from(links) });
    cmd.flush();
    Physics { join, cmd }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(uid: &str) -> Card {
        Card { uid: uid.into(), title: String::new(), pos: [0.0, 0.0], natural: [280.0, 112.0], colour: 0 }
    }

    #[test]
    fn links_become_rows_of_shown_cards_only() {
        let cards = vec![card("a"), card("b"), card("c")];
        let links: HashMap<String, Vec<String>> = HashMap::from([
            ("a".to_string(), vec!["b".to_string(), "z".to_string()]),
            ("c".to_string(), vec!["a".to_string(), "c".to_string()]),
        ]);
        // "z" is not shown (R28) and a link to itself is no link.
        assert_eq!(link_pairs(&cards, &links), [(0, 1), (2, 0)]);
    }
}
