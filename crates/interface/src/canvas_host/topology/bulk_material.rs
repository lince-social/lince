use super::*;
use lince_specimen::properties::bulk::{Assignment, Measurement};
pub(super) const KEY: &str = "physical.bulk-density.v1";
pub(super) fn get(scene: &Scene, id: Pid) -> Option<Assignment> {
    serde_json::from_str(setting(scene, id, KEY)?).ok()
}
pub(super) fn ops(id: Pid, a: Assignment) -> Result<Vec<SceneOp>, String> {
    a.summary()?;
    let text = serde_json::to_string(&a).map_err(|e| e.to_string())?;
    use lince_specimen::properties::binding::{Binding, KEY as EFFECTIVE};
    let q = a.chosen.resolve()?;
    let material = &a.chosen;
    let effective = Binding {
        material: material.material.clone(),
        source: material.source.clone(),
        source_revision: lince_laboratory::specimen::identity(text.as_bytes()),
        conditions: material.conditions.clone(),
        kg_m3: q.kg_m3,
        standard_uncertainty: Some(q.sigma_kg_m3),
    };
    Ok(vec![
        SceneOp::Setting {
            pid: id,
            key: EFFECTIVE.into(),
            value: Some(Value::Text(effective.encode()?.into())),
        },
        SceneOp::Setting {
            pid: id,
            key: KEY.into(),
            value: Some(Value::Text(text.into())),
        },
    ])
}
pub(super) fn fixture(wood: bool) -> Assignment {
    Assignment {
        chosen: Measurement {
            material: if wood { "wood coupon" } else { "steel coupon" }.into(),
            source: "Authored balance and displacement fixture B16 (illustrative measurements)"
                .into(),
            conditions: if wood {
                "293 K, 12% moisture"
            } else {
                "293 K, atmospheric"
            }
            .into(),
            mass_g: if wood { 6.5 } else { 78.5 },
            sigma_g: 0.02,
            volume_cm3: 10.,
            sigma_cm3: 0.01,
            correlation: 0.,
        },
        comparison: None,
    }
}
