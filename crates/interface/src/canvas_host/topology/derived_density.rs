//! An occurrence-local specimen variant and its candidate live separately from the
//! effective material setting. Applying a ready candidate journals both in one batch.
use super::*;
use lince_specimen::{
    crystal::{Number, read_cif},
    properties::{
        Evidence,
        binding::{self, Binding},
        density,
    },
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
const KEY: &str = "laboratory.derived-density.v1";
const CELL: &str = include_str!("../../../../specimen/tests/data/cell.cif");
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(super) enum State {
    Pending,
    Invalid(String),
    Ready(Binding),
    Applied(String),
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(super) struct Variant {
    pub site: String,
    pub occupancy: String,
    pub cell: String,
    pub material: String,
    pub conditions: String,
    pub state: State,
    pub base: Option<String>,
    #[serde(default)]
    pub generation: Option<String>,
}
impl Default for Variant {
    fn default() -> Self {
        Self {
            site: "O1".into(),
            occupancy: "0.5".into(),
            cell: "5 5 8 90 90 120".into(),
            material: "rod-local crystal".into(),
            conditions: "reference cell, 293 K".into(),
            state: State::Pending,
            base: None,
            generation: None,
        }
    }
}
pub(super) fn read(scene: &Scene, id: Pid) -> Option<Variant> {
    serde_json::from_str(setting(scene, id, KEY)?).ok()
}
pub(super) fn active(scene: &Scene, id: Pid) -> Option<Binding> {
    serde_json::from_str(setting(scene, id, binding::KEY)?).ok()
}
fn candidate(v: &Variant) -> Result<Binding, String> {
    let mut crystal = read_cif(CELL)?;
    let axes: Vec<_> = v.cell.split_whitespace().collect();
    crystal.set_cell(axes.try_into().map_err(|_| "expected a b c α β γ")?)?;
    let site = crystal
        .sites()
        .iter()
        .find(|s| s.label == v.site)
        .ok_or("source site missing")?;
    let coords = site.fractional.map(|n| n.value.to_string());
    crystal.edit_site(
        &v.site,
        [&coords[0], &coords[1], &coords[2]],
        Some(&v.occupancy),
    )?;
    let mut bytes = Vec::new();
    crystal.write_to(&mut bytes)?;
    let revision = lince_laboratory::specimen::identity(&bytes);
    let mass = |value| Number {
        value,
        uncertainty: None,
    };
    let m = BTreeMap::from([(6, mass(12.0)), (8, mass(16.0))]);
    let result = density::derive(
        &crystal,
        Evidence {
            specimen_revision: revision.clone(),
            data_source: "B08 authored C=12 and O=16 g/mol".into(),
            conditions: v.conditions.clone(),
        },
        &m,
    )?;
    let out = Binding {
        source: "B08 CIF and synthetic C/O molar masses".into(),
        source_revision: revision,
        material: v.material.clone(),
        conditions: v.conditions.clone(),
        kg_m3: result.kg_m3,
        standard_uncertainty: result.independent_std_kg_m3,
    };
    out.validate()?;
    Ok(out)
}
pub(in crate::canvas_host) enum Change {
    Edit {
        site: String,
        occupancy: String,
        cell: String,
        material: String,
        conditions: String,
    },
    Review {
        generation: Pid,
        draft: Box<Change>,
    },
    Exit(Pid),
    #[cfg(test)]
    Evaluate,
    Adopt,
    Discard,
}
fn setting_op(id: Pid, key: &str, text: Option<String>) -> SceneOp {
    SceneOp::Setting {
        pid: id,
        key: key.into(),
        value: text.map(|s| Value::Text(s.into())),
    }
}
pub(super) fn edit(scene: &Scene, id: Pid, change: Change) -> Result<Vec<SceneOp>, String> {
    let active = setting(scene, id, binding::KEY).map(str::to_owned);
    let mut v = read(scene, id).unwrap_or_default();
    let mut ops = vec![];
    let (change, review) = match change {
        Change::Review { generation, draft } => (*draft, Some(generation)),
        Change::Exit(generation) => {
            if v.generation.as_deref() != Some(generation.ulid().as_str()) {
                return Err(
                    "A newer specimen draft is available. Recompute before leaving.".into(),
                );
            }
            (Change::Adopt, None)
        }
        change => (change, None),
    };
    match change {
        Change::Edit {
            site,
            occupancy,
            cell,
            material,
            conditions,
        } => {
            v = Variant {
                site,
                occupancy,
                cell,
                material,
                conditions,
                state: State::Pending,
                base: active,
                generation: None,
            };
        }
        Change::Review { .. } | Change::Exit(_) => return Err("Invalid nested draft.".into()),
        #[cfg(test)]
        Change::Evaluate => {
            v.generation = None;
            v.base = active;
            v.state = match candidate(&v) {
                Ok(b) => State::Ready(b),
                Err(e) => State::Invalid(e),
            }
        }
        Change::Adopt => {
            let State::Ready(c) = &v.state else {
                return Err("candidate is pending, invalid or already applied".into());
            };
            if v.base != active {
                return Err(
                    "material changed after evaluation; recompute to review the new base".into(),
                );
            }
            if &candidate(&v)? != c {
                return Err("stale source; recompute before adoption".into());
            }
            let text = c.encode()?;
            v.state = State::Applied(c.source_revision.clone());
            ops.push(setting_op(id, binding::KEY, Some(text)));
        }
        Change::Discard => return Ok(vec![setting_op(id, KEY, None)]),
    }
    if let Some(generation) = review {
        v.generation = Some(generation.ulid());
        v.state = match candidate(&v) {
            Ok(b) => State::Ready(b),
            Err(e) => State::Invalid(e),
        };
    }
    ops.push(setting_op(
        id,
        KEY,
        Some(serde_json::to_string(&v).map_err(|e| e.to_string())?),
    ));
    Ok(ops)
}
