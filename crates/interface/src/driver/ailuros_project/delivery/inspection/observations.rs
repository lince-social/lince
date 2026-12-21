//! A later reading supersedes, but cannot erase, the earlier inspection.
use super::*;
use lince_ailuros_project::study::measurement::Setup;
use serde_json::Value;

pub(in crate::driver::ailuros_project::delivery) fn unit(id: &str) -> &'static str {
    match id {
        "fit" | "drills" => "mm",
        "continuity" => "groups",
        _ => "faces",
    }
}

pub(super) fn judge_with(
    id: &str,
    observed: &str,
    expected: &Expected,
    setup: &Setup,
) -> Result<Judged, String> {
    setup.validate(unit(id))?;
    let e = setup.uncertainty;
    if id == "drills" {
        return drills(observed, expected, decimal(e)?);
    }
    let nominal = judge(id, observed, expected)?;
    if matches!(&nominal, Judged::Fails(_)) {
        return Ok(nominal);
    }
    let conclusive = match id {
        "fit" => {
            let radius = decimal(e)?;
            let mut clear = true;
            for gap in numbers(observed, true)? {
                let scale = gap.scale.max(radius.scale);
                if gap.rescale(scale).ok_or(RANGE)?.mantissa
                    <= radius.rescale(scale).ok_or(RANGE)?.mantissa
                {
                    clear = false;
                }
            }
            clear
        }
        "continuity" | "faces" => e == 0.,
        _ => false,
    };
    if !conclusive {
        return Ok(Judged::Fails(format!(
            "inconclusive within ±{e} {}. Refine the measurement",
            setup.unit
        )));
    }
    Ok(nominal)
}

pub(super) fn location(id: &str, index: usize) -> String {
    if index == 1 {
        path(id)
    } else {
        format!("{INSPECTION}{id}.{index:06}.json")
    }
}
pub(super) struct History {
    pub count: usize,
    pub latest: Option<(String, Value, Setup)>,
    pub digest: Option<String>,
}
pub(super) fn history(s: &Session, id: &str) -> Result<History, String> {
    let prefix = format!("{INSPECTION}{id}.");
    let mut h = History {
        count: 0,
        latest: None,
        digest: None,
    };
    let count = s
        .sources()
        .range(prefix.clone()..)
        .take_while(|(path, _)| path.starts_with(&prefix))
        .filter(|(path, _)| path.ends_with(".json"))
        .count();
    for i in 1..=count {
        let at = location(id, i);
        let member = s
            .sources()
            .get(&at)
            .filter(|f| f.role == Role::Evidence)
            .ok_or_else(|| format!("Missing inspection observation · {at}"))?;
        let v: Value = serde_json::from_slice(&member.bytes).map_err(|e| format!("{at} · {e}"))?;
        if v["schema"] != SCHEMA
            || v["step"] != id
            || v["sequence"].as_u64() != Some(i as u64)
            || v.get("prior_sha256") != Some(&serde_json::json!(h.digest))
        {
            return Err(format!(
                "The inspection history is incomplete or inconsistent at {at}."
            ));
        }
        let settings: Setup =
            serde_json::from_value(v["acquisition"].clone()).map_err(|e| format!("{at} · {e}"))?;
        settings.validate(unit(id))?;
        h.count = i;
        h.digest = Some(member.digest.clone());
        h.latest = Some((at, v, settings));
    }
    Ok(h)
}
pub(crate) fn describe(s: &Session, id: &str) -> Result<String, String> {
    let history = history(s, id)?;
    let Some((path, document, setup)) = history.latest else {
        return Ok(NOT_RECORDED.into());
    };
    Ok(format!(
        "{} record(s) · latest {path} · {} · observed {} · inspected revision {}",
        history.count,
        setup.describe(),
        document["observed"],
        document["revision"]
    ))
}
