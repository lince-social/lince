//! The accounted supply network kept in the project (Ailuros 12, **deliver losses by location to
//! 07 and the matching elements to 13**).
//!
//! `Account for every supply and return` keeps its result as `bench/paths/account.network.json`,
//! a **derived** member made by [`PRODUCER`] from `bench/power.json` and the bench and boards it
//! followed: changing any of them makes it stale, never silently current. Every conductor is one
//! [`KeptElement`]: the object it is, its two nodes, its resistance with its basis and revision,
//! the current and loss of the active state, the loads whose supply and return it carries and,
//! on the bench or a board, where it runs.
//!
//! - **07** takes [`Network::losses`]: each loss in watts at its board, its two ends in board
//!   nanometres and the copper layers it spans: the heat sources it places on those surfaces.
//! - **13** takes [`Network::elements`]: each resistance between its two named nodes, a pad's node
//!   naming the pads that stand at it, so an experiment can put the same elements between the
//!   same terminals.

use serde::{Deserialize, Serialize};

use super::account::Account;
use super::copper::Place;
use crate::session::Session;
use crate::Error;

/// Where the network is kept.
pub const PATH: &str = "bench/paths/account.network.json";
/// Its schema.
pub const SCHEMA: &str = "lince.power-network/1";
/// What makes it.
pub const PRODUCER: &str = "lince-ailuros-project power::account";

/// Where a kept element runs.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KeptPlace {
    /// The board member path, or `bench/layout.json`.
    pub board: String,
    /// Its two ends, nanometres in the board's own frame.
    pub from: [i64; 2],
    pub to: [i64; 2],
    /// The copper layers it spans; empty on the bench and for a pad.
    pub layers: [String; 2],
}

/// One conductor of the network.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KeptElement {
    /// The object it is, as [`crate::objects::ObjectRef::to_text`] writes it.
    pub at: String,
    /// It in a builder's words.
    pub what: String,
    /// The two nodes it joins.
    pub a: String,
    pub b: String,
    /// Ω.
    pub ohms: f64,
    pub basis: String,
    pub revision: String,
    /// The active state's current through it (A) and its loss (W).
    pub amps: f64,
    pub watts: f64,
    pub place: Option<KeptPlace>,
    /// The loads and converters whose supply, and whose return, it carries.
    pub supply_of: Vec<String>,
    pub return_of: Vec<String>,
}

/// The kept network.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Network {
    schema: String,
    /// The ambient the account was read at, °C.
    pub ambient_c: Option<f64>,
    /// The source's voltage, V, and what it delivers, A.
    pub source_volts: f64,
    pub source_amps: f64,
    pub elements: Vec<KeptElement>,
}

impl Network {
    /// `account`'s conductors, each with its nodes, place and the routes it covers.
    pub fn of(account: &Account) -> Network {
        let elements = account
            .pieces
            .iter()
            .enumerate()
            .map(|(index, p)| {
                let (supply_of, return_of) = account.covers(index);
                KeptElement {
                    at: p.at.to_text(),
                    what: p.what.clone(),
                    a: p.nodes.0.clone(),
                    b: p.nodes.1.clone(),
                    ohms: p.ohms,
                    basis: p.basis.estimate().label().to_owned(),
                    revision: p.revision.0.clone(),
                    amps: p.amps,
                    watts: p.watts,
                    place: p.place.as_ref().map(|place| KeptPlace {
                        board: place.board.clone(),
                        from: place.from,
                        to: place.to,
                        layers: [place.layers.0.clone(), place.layers.1.clone()],
                    }),
                    supply_of,
                    return_of,
                }
            })
            .collect();
        Network {
            schema: SCHEMA.to_owned(),
            ambient_c: account.ambient_c,
            source_volts: account.source_volts,
            source_amps: account.source_amps,
            elements,
        }
    }

    /// Its bytes.
    pub fn bytes(&self) -> Result<Vec<u8>, Error> {
        let mut out = serde_json::to_vec_pretty(self)
            .map_err(|e| Error::Refused(format!("the accounted network cannot be written: {e}")))?;
        out.push(b'\n');
        Ok(out)
    }

    /// A kept network read back.
    pub fn read(bytes: &[u8]) -> Result<Network, Error> {
        let kept: Network = serde_json::from_slice(bytes)
            .map_err(|e| Error::Refused(format!("the accounted network does not read: {e}")))?;
        if kept.schema != SCHEMA {
            return Err(Error::Refused(format!(
                "the accounted network declares {:?}; this build reads {SCHEMA}",
                kept.schema
            )));
        }
        Ok(kept)
    }

    /// For 07: each loss where it is, watts, with what dissipates it. A cable, which runs off
    /// the bench and the boards, has no place and is left out.
    pub fn losses(&self) -> Vec<(Place, &str, f64)> {
        self.elements
            .iter()
            .filter_map(|e| {
                let p = e.place.as_ref()?;
                Some((
                    Place {
                        board: p.board.clone(),
                        from: p.from,
                        to: p.to,
                        layers: (p.layers[0].clone(), p.layers[1].clone()),
                    },
                    e.what.as_str(),
                    e.watts,
                ))
            })
            .collect()
    }

    /// For 13: each element as one resistance between its two named nodes, with the object it
    /// is: `(a, b, ohms, at)`.
    pub fn elements(&self) -> Vec<(&str, &str, f64, &str)> {
        self.elements
            .iter()
            .map(|e| (e.a.as_str(), e.b.as_str(), e.ohms, e.at.as_str()))
            .collect()
    }
}

/// Keeps `account` in `session` as the derived [`PATH`], made from `inputs`.
pub fn keep(session: &mut Session, account: &Account, inputs: Vec<String>) -> Result<(), Error> {
    session.stage_derived(
        PATH,
        Network::of(account).bytes()?,
        inputs,
        PRODUCER.to_owned(),
    )
}

/// The network `session` keeps, when it keeps one.
pub fn kept(session: &Session) -> Option<Result<Network, Error>> {
    session.bytes_of(PATH).map(Network::read)
}
