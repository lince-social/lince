use serde::{Deserialize, Serialize};

use super::account::Account;
use super::copper::Place;
use crate::session::Session;
use crate::Error;

pub const PATH: &str = "bench/paths/account.network.json";
pub const SCHEMA: &str = "lince.power-network/1";
pub const PRODUCER: &str = "lince-ailuros-project power::account";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KeptPlace {
    pub board: String,
    pub from: [i64; 2],
    pub to: [i64; 2],
    pub layers: [String; 2],
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KeptElement {
    pub at: String,
    pub what: String,
    pub a: String,
    pub b: String,
    pub ohms: f64,
    pub basis: String,
    pub revision: String,
    pub amps: f64,
    pub watts: f64,
    pub place: Option<KeptPlace>,
    pub supply_of: Vec<String>,
    pub return_of: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Network {
    schema: String,
    pub ambient_c: Option<f64>,
    pub source_volts: f64,
    pub source_amps: f64,
    pub elements: Vec<KeptElement>,
}

impl Network {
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

    pub fn bytes(&self) -> Result<Vec<u8>, Error> {
        let mut out = serde_json::to_vec_pretty(self)
            .map_err(|e| Error::Refused(format!("the accounted network cannot be written: {e}")))?;
        out.push(b'\n');
        Ok(out)
    }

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

    pub fn elements(&self) -> Vec<(&str, &str, f64, &str)> {
        self.elements
            .iter()
            .map(|e| (e.a.as_str(), e.b.as_str(), e.ohms, e.at.as_str()))
            .collect()
    }
}

pub fn keep(session: &mut Session, account: &Account, inputs: Vec<String>) -> Result<(), Error> {
    session.stage_derived(
        PATH,
        Network::of(account).bytes()?,
        inputs,
        PRODUCER.to_owned(),
    )
}

pub fn kept(session: &Session) -> Option<Result<Network, Error>> {
    session.bytes_of(PATH).map(Network::read)
}
