//! The Visibility Castle uses the Cell's permission checks and revision-checked
//! saves. A preview uses exactly the same policy evaluator, entirely in memory.
mod configuration;
pub(in crate::adapter) mod drawing;
pub(crate) mod map;
pub(crate) mod shader;
pub(in crate::adapter) mod simulation;
#[cfg(test)]
pub(crate) use simulation::Fixture as SimulationFixture;

use super::runs::{Run, RunCtx, Work};
use crate::bus::Reply;
use lince_spaces::visibility::model as ui;
use nucleus::visibility as vis;
use std::sync::Arc;

fn domain(data: ui::Data) -> vis::Data {
    match data {
        ui::Data::Record => vis::Data::Record,
        ui::Data::Place => vis::Data::Place,
        ui::Data::LiveLocation => vis::Data::LiveLocation,
    }
}

fn policy(p: &ui::Policy, data: ui::Data) -> Result<vis::Policy, String> {
    let convert = |c: &ui::Condition| {
        let bound = |b: ui::Bound| vis::Bound {
            value: b.value,
            inclusive: b.inclusive,
        };
        vis::Condition {
            lower: c.lower.map(bound),
            upper: c.upper.map(bound),
            organs: c.organs.clone(),
            persons: c.persons.clone(),
            radius_metres: c.radius_metres,
        }
    };
    let p = vis::Policy {
        include: p.include.iter().map(convert).collect(),
        exclude: p.exclude.iter().map(convert).collect(),
    };
    p.validate_for(domain(data))?;
    Ok(p)
}

pub fn preview(ctx: &ui::Context, draft: &ui::Policy) -> Result<Vec<String>, String> {
    let p = policy(draft, ctx.data)?;
    let mut lines = Vec::with_capacity(ctx.organs.len());
    let numbered = |v: &[usize]| {
        v.iter()
            .map(|n| (n + 1).to_string())
            .collect::<Vec<_>>()
            .join(", ")
    };
    for organ in &ctx.organs {
        let d = p.decide(&organ.uid, organ.proximity);
        let access = if organ.blocked || organ.proximity.is_none() || !d.allowed {
            "Denied by these rules".into()
        } else {
            d.radius_metres.map_or_else(
                || "Allowed · exact point".to_owned(),
                |r| format!("Allowed · approximate area, radius {r} m"),
            )
        };
        let proximity = organ
            .proximity
            .map_or_else(|| "unavailable".into(), |p| p.to_string());
        lines.push(format!(
            "{} · {access} · proximity {proximity} · include [{}], exclude [{}]",
            organ.label,
            numbered(&d.included_by),
            numbered(&d.excluded_by)
        ));
    }
    let people = ctx.persons.iter().filter(|person| {
        p.include
            .iter()
            .chain(&p.exclude)
            .any(|r| r.persons.contains(&person.uid))
    });
    for (i, (person, organ)) in people
        .flat_map(|person| ctx.organs.iter().map(move |organ| (person, organ)))
        .take(65)
        .enumerate()
    {
        if i == 64 {
            lines.push("Showing at most 64 Person/Organ combinations".into());
            break;
        }
        let d = p.decide_principal(&organ.uid, Some(&person.uid), organ.proximity);
        let named = d
            .included_by
            .iter()
            .any(|&i| !p.include[i].persons.is_empty());
        let result = if !organ.blocked && d.allowed && (organ.proximity.is_some() || named) {
            "Allowed by these rules"
        } else {
            "Denied by these rules"
        };
        lines.push(format!(
            "Person {} via {} · {result}",
            person.label, organ.label
        ));
    }
    Ok(lines)
}

struct Visibility(vis::Command);

pub fn run(
    spec: &str,
    _: Option<&str>,
    _: &dyn Fn(u64) -> Option<String>,
) -> Option<Result<Box<dyn Run>, String>> {
    let body = spec.strip_prefix(ui::PREFIX)?;
    Some((|| {
        if body.len() > 32 * 1024 {
            return Err("Visibility request is too large".into());
        }
        let request: ui::Request = serde_json::from_str(body).map_err(|e| e.to_string())?;
        let cmd = match request {
            ui::Request::Context { record_uid, data } => vis::Command::Context {
                record_uid,
                data: domain(data),
            },
            ui::Request::Save {
                record_uid,
                data,
                policy: draft,
                expected_revision,
            } => vis::Command::Save {
                record_uid,
                data: domain(data),
                expected_revision,
                policy: policy(&draft, data)?,
            },
        };
        Ok(Box::new(Visibility(cmd)) as Box<dyn Run>)
    })())
}

impl Run for Visibility {
    fn start(self: Box<Self>, engine: Arc<engine::Engine>, _: RunCtx) -> Work {
        Box::pin(async move {
            let work = engine.visibility_request(self.0, None);
            let result = tokio::time::timeout(std::time::Duration::from_secs(15), work)
                .await
                .map_err(|_| Arc::from("Visibility request timed out; reload before saving"))?
                .map_err(|e| Arc::from(e.to_string()))?;
            let data = result.data.ok_or("Visibility rules unavailable")?;
            let ctx: ui::Context =
                serde_json::from_value(data).map_err(|e| Arc::from(e.to_string()))?;
            Ok(Some(Reply::new(Arc::new(ctx))))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exclusions_and_blocked_devices_override_an_included_radius() {
        let ctx = ui::Context {
            record_uid: "r_sample".into(),
            data: ui::Data::Place,
            records: vec![],
            persons: vec![],
            saved: None,
            organs: [
                ("Desk", Some(1), false),
                ("Far", Some(4), false),
                ("Blocked", Some(1), true),
            ]
            .map(|(name, proximity, blocked)| ui::Organ {
                uid: name.into(),
                label: name.into(),
                proximity,
                blocked,
            })
            .to_vec(),
        };
        let rules = ui::Policy {
            include: vec![ui::Condition {
                radius_metres: Some(500),
                ..Default::default()
            }],
            exclude: vec![ui::Condition {
                lower: Some(ui::Bound {
                    value: 4,
                    inclusive: true,
                }),
                ..Default::default()
            }],
        };
        let lines = preview(&ctx, &rules).unwrap();
        assert!(lines[0].contains("radius 500 m"));
        assert!(lines[1].contains("Denied") && lines[1].contains("exclude [1]"));
        assert!(lines[2].contains("Denied"));
        assert!(policy(&rules, ui::Data::Record).is_err());
    }
}
