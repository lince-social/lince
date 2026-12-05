//! Review and publish a local place manifest together with its authored attachment layer.
use crate::place_form::Form;
use serde_json::{Map, Value, json};
const FORM: Form = Form {
    fields: &[
        (
            "Accepted manifest",
            r#"{"revision":"A","sources":{"survey":{"revision":"1","capture":"2025-01","bytes":420,"support":{"deck":2.0}},"photo":{"revision":"1","capture":"2025-02","bytes":180,"support":{}}}}"#,
        ),
        (
            "Candidate changes",
            r#"{"base":"A","revision":"B","sources":{"survey":{"revision":"2","capture":"2026-01","bytes":460,"support":{"deck":2.01}},"photo":{"revision":"2","capture":"2026-03","bytes":220,"support":{}}}}"#,
        ),
        ("Source policies", r#"{"survey":"follow","photo":"pin"}"#),
        (
            "Placements",
            r#"[{"id":"marker","pose":[1,2,5]},{"id":"lamp","pose":[0,0,2.5],"attachment":{"source":"survey","surface":"deck","tolerance":0.05}}]"#,
        ),
        ("Repairs (placement to surface or null to fix)", "{}"),
        ("Previous adoption for undo", "null"),
    ],
    actions: &[
        "Compare revisions",
        "Adopt changes",
        "Reject candidate",
        "Undo adoption",
    ],
    apply,
};
fn parse(s: &str) -> Result<Value, String> {
    serde_json::from_str(s).map_err(|e| e.to_string())
}
fn map(v: &Value) -> Result<&Map<String, Value>, String> {
    v.as_object()
        .ok_or_else(|| "Expected a source map".to_string())
}
fn name<'a>(v: &'a Value, k: &str) -> Result<&'a str, String> {
    v[k].as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| format!("Missing {k}"))
}
fn bytes(src: &Value) -> Result<u64, String> {
    src["bytes"]
        .as_u64()
        .ok_or_else(|| "Missing resident byte count".into())
}
fn apply(action: &str, v: &[String]) -> Result<(Vec<String>, String), String> {
    let mut next = v.to_vec();
    if action == "Reject candidate" {
        next[1] = "null".into();
        next[4] = "{}".into();
        return Ok((
            next,
            "Candidate discarded. Current sources and placements retained.".into(),
        ));
    }
    if action == "Undo adoption" {
        let previous = parse(&v[5])?;
        if previous["adopted"] != parse(&v[0])? || previous["after_placements"] != parse(&v[3])? {
            return Err("Undo requires the unchanged adopted revision and placements".into());
        }
        next[0] = previous["manifest"].to_string();
        next[3] = previous["placements"].to_string();
        next[5] = "null".into();
        return Ok((
            next,
            "Previous local manifest and placements restored.".into(),
        ));
    }
    let old = parse(&v[0])?;
    let candidate = parse(&v[1])?;
    let policy = parse(&v[2])?;
    let placements = parse(&v[3])?;
    let repairs = parse(&v[4])?;
    let head = name(&old, "revision")?;
    let revision = name(&candidate, "revision")?;
    if name(&candidate, "base")? != head || head == revision {
        return Err("Candidate targets a different accepted revision".into());
    }
    let mut adopted = old.clone();
    let mut report = Vec::new();
    let mut prior = 0u64;
    let mut staged = 0u64;
    for s in map(&old["sources"])?.values() {
        prior = prior.checked_add(bytes(s)?).ok_or("Size overflow")?
    }
    for (k, s) in map(&candidate["sources"])? {
        match policy[k].as_str() {
            Some("pin") => {
                report.push(format!("{k} pinned at {}", old["sources"][k]["revision"]));
                continue;
            }
            Some("follow") => {}
            _ => return Err(format!("Choose pin or follow for {k}")),
        }
        if s.is_null() {
            adopted["sources"]
                .as_object_mut()
                .ok_or("Missing accepted sources")?
                .remove(k);
            report.push(format!("{k} removed"));
            continue;
        }
        let new = name(s, "revision")?;
        let capture = name(s, "capture")?;
        map(&s["support"])?;
        if &old["sources"][k] == s {
            continue;
        }
        if old["sources"][k]["revision"].as_str() == Some(new) {
            return Err(format!("{k} changes an immutable revision"));
        }
        staged = staged.checked_add(bytes(s)?).ok_or("Size overflow")?;
        report.push(format!(
            "{k} {} → {new} captured {capture}; support {}",
            old["sources"][k]["revision"], s["support"]
        ));
        adopted["sources"][k] = s.clone();
    }
    adopted["revision"] = json!(revision);
    let mut attached = placements.clone();
    let mut unresolved = Vec::new();
    for p in attached.as_array_mut().ok_or("Placements must be a list")? {
        if p["attachment"].is_null() {
            continue;
        }
        let id = name(p, "id")?.to_owned();
        let source = name(&p["attachment"], "source")?.to_owned();
        let surface = name(&p["attachment"], "surface")?.to_owned();
        let old_z = old["sources"][&source]["support"][&surface].as_f64();
        let explicit = map(&repairs)?.get(&id);
        if explicit == Some(&Value::Null) {
            p.as_object_mut()
                .ok_or("Invalid placement")?
                .remove("attachment");
            continue;
        }
        let target = match explicit {
            Some(x) => x
                .as_str()
                .ok_or("A repair needs an existing surface name or null")?,
            None => &surface,
        };
        let z = adopted["sources"][&source]["support"][target].as_f64();
        let tol = p["attachment"]["tolerance"]
            .as_f64()
            .filter(|x| *x >= 0.)
            .ok_or("Invalid attachment tolerance")?;
        let pose =
            serde_json::from_value::<[f64; 3]>(p["pose"].clone()).map_err(|e| e.to_string())?;
        match old_z.zip(z) {
            Some((a, b)) if explicit.is_some() || (a - b).abs() <= tol => {
                p["pose"] = json!([pose[0], pose[1], pose[2] + (b - a)]);
                p["attachment"]["surface"] = json!(target);
            }
            _ => unresolved.push(format!(
                "{id}: repair {source}/{surface}, retained pose {pose:?}"
            )),
        }
    }
    report.push(format!(
        "Accepted {prior} bytes; staged {staged}; peak {} bytes.",
        prior.checked_add(staged).ok_or("Peak size overflow")?
    ));
    report.extend(unresolved.iter().cloned());
    if action == "Adopt changes" {
        if !unresolved.is_empty() {
            return Err(report.join("\n"));
        }
        next[5]=json!({"manifest":old,"placements":placements,"after_placements":attached,"adopted":adopted}).to_string();
        next[0] = adopted.to_string();
        next[3] = attached.to_string();
        next[1] = "null".into();
        next[4] = "{}".into();
    }
    Ok((next, report.join("\n")))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn offline_review_adopt_undo() {
        let v = FORM
            .fields
            .iter()
            .map(|(_, s)| s.to_string())
            .collect::<Vec<_>>();
        assert_eq!(apply(FORM.actions[0], &v).unwrap().0, v);
        let (n, _) = apply(FORM.actions[1], &v).unwrap();
        assert_eq!(parse(&n[0]).unwrap()["sources"]["photo"]["revision"], "1");
        let p = parse(&n[3]).unwrap();
        assert_eq!(p[0]["pose"], json!([1, 2, 5]));
        assert!((p[1]["pose"][2].as_f64().unwrap() - 2.51).abs() < 1e-9);
        let old = apply(FORM.actions[3], &n).unwrap().0;
        assert_eq!(parse(&old[0]).unwrap(), parse(&v[0]).unwrap());
    }
}

crate::place_form::declare_form!(
    "curated_revision",
    "Review curated place revisions",
    "Pin or follow local source contributions, repair attachments, adopt and undo a place update."
);
