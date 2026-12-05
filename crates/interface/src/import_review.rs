use crate::place_form::Form;
use lince_world::reimport::{Element, Match, compare};
use serde_json::{Map, Value, json};

const FORM: Form = Form {
    fields: &[
        (
            "Previous elements",
            r#"[{"id":"door","shape":[2,1,1],"at":[0,0,0],"normal":[0,0,1]},{"id":"post","shape":[8,4,4],"at":[4,0,0],"normal":[0,0,1]}]"#,
        ),
        (
            "Candidate elements",
            r#"[{"id":"arch","shape":[2,1,1],"at":[0,0,0],"normal":[0,0,1]}]"#,
        ),
        (
            "Local overrides and placements",
            r#"[{"source":"door","paint":"blue","record":"design","pose":[0,0,0]},{"source":"post","pose":[4,0,1]}]"#,
        ),
        ("Explicit repairs (old to new ID or null for fixed)", "{}"),
        ("Maximum displacement (m)", "0.01"),
        ("Maximum normal deviation (degrees)", "5"),
    ],
    actions: &["Review refresh", "Adopt reviewed revision"],
    apply,
};
fn rows(s: &str) -> Result<Vec<Value>, String> {
    serde_json::from_str(s).map_err(|e| e.to_string())
}
/// Snapshot material-group geometry through the same import path as a placed glTF/GLB.
fn source_rows(input: &str) -> Result<Vec<Value>, String> {
    let Some(path) = input.trim().strip_prefix('@') else {
        return rows(input);
    };
    let file = std::path::Path::new(path.trim());
    let model = lince_world::model::import_file(file).map_err(|e| e.to_string())?;
    if model.meshes.len() > 256 {
        return Err("Review at most 256 material groups at once".into());
    }
    let gltf = gltf::Gltf::open(file).map_err(|e| e.to_string())?;
    let names = gltf
        .materials()
        .map(|m| m.name().map(str::to_owned))
        .collect::<Vec<_>>();
    let mut snapshot = Vec::new();
    for (i, mesh) in model.meshes.iter().enumerate() {
        let name = names
            .get(mesh.material)
            .and_then(Option::as_deref)
            .filter(|s| {
                !s.is_empty() && names.iter().filter(|n| n.as_deref() == Some(*s)).count() == 1
            });
        let label = name.map_or_else(|| format!("mesh:{i}"), |s| format!("material:{s}"));
        let e = Element::from_mesh(name.map(str::to_owned), mesh)
            .ok_or("Invalid imported mesh geometry")?;
        snapshot.push(
            json!({"id":label,"stable":e.id,"at":e.position,"normal":e.normal,"shape":e.shape}),
        );
    }
    if json!(&snapshot).to_string().len() > 8192 {
        return Err("Choose a smaller model so its review snapshot fits the native editor".into());
    }
    Ok(snapshot)
}
fn elements(v: &[Value]) -> Result<Vec<Element>, String> {
    v.iter()
        .map(|e| {
            let arr = |k: &str| {
                serde_json::from_value::<[f64; 3]>(e[k].clone()).map_err(|e| e.to_string())
            };
            Ok(Element {
                id: e
                    .get("stable")
                    .unwrap_or(&e["id"])
                    .as_str()
                    .map(str::to_owned),
                position: arr("at")?,
                normal: arr("normal")?,
                shape: arr("shape")?,
            })
        })
        .collect()
}
fn apply(action: &str, v: &[String]) -> Result<(Vec<String>, String), String> {
    let old = source_rows(&v[0])?;
    let new = source_rows(&v[1])?;
    let mut local = rows(&v[2])?;
    let repairs: Map<String, Value> = serde_json::from_str(&v[3]).map_err(|e| e.to_string())?;
    for set in [&old, &new] {
        let mut ids = std::collections::BTreeSet::new();
        for e in set {
            let id = e["id"].as_str().ok_or("Missing source handle")?;
            if id.is_empty() || !ids.insert(id) {
                return Err("Invalid or duplicate source handle".into());
            }
        }
    }
    let old_elements = elements(&old)?;
    let new_elements = elements(&new)?;
    let matched = compare(
        &old_elements,
        &new_elements,
        v[4].parse().map_err(|_| "Invalid distance")?,
        v[5].parse().map_err(|_| "Invalid angle")?,
    )?;
    let mut report = vec![format!(
        "Previous handles: {:?}. Candidate handles: {:?}.",
        old.iter().map(|e| &e["id"]).collect::<Vec<_>>(),
        new.iter().map(|e| &e["id"]).collect::<Vec<_>>()
    )];
    let mut unresolved = 0;
    for entry in &mut local {
        let row = entry.as_object_mut().ok_or("Expected an override object")?;
        let Some(source) = row.get("source").and_then(Value::as_str).map(str::to_owned) else {
            continue;
        };
        let i = old
            .iter()
            .position(|e| e["id"].as_str() == Some(source.as_str()))
            .ok_or("Override refers to unknown previous source")?;
        let id = |j: usize| new[j]["id"].as_str().unwrap_or_default();
        let target = match repairs.get(&source) {
            Some(Value::Null) => None,
            Some(Value::String(s)) if new.iter().any(|e| e["id"].as_str() == Some(s.as_str())) => {
                Some(s.as_str())
            }
            Some(_) => return Err(format!("Unknown repair for {source}")),
            None => match &matched[i] {
                Match::Verified(j) => Some(id(*j)),
                m => {
                    unresolved += 1;
                    let choices = match m {
                        Match::Review(c) => c.iter().map(|&j| id(j)).collect::<Vec<_>>(),
                        _ => Vec::new(),
                    };
                    report.push(format!(
                        "{source} needs repair; candidates {choices:?}; retained pose {}",
                        row.get("pose").unwrap_or(&Value::Null)
                    ));
                    continue;
                }
            },
        };
        report.push(format!(
            "{source} → {}; retained authored values",
            target.unwrap_or("fixed placement")
        ));
        row.insert("source".into(), json!(target));
    }
    let mut fields = v.to_vec();
    if v[0].trim().starts_with('@') {
        fields[0] = json!(&old).to_string()
    }
    if v[1].trim().starts_with('@') {
        fields[1] = json!(&new).to_string()
    }
    if action == "Adopt reviewed revision" {
        if unresolved > 0 {
            return Err(report.join("\n"));
        }
        fields[0] = fields[1].clone();
        fields[2] = json!(local).to_string();
        fields[3] = "{}".into();
    }
    Ok((fields, report.join("\n")))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn missing_retains_pose_until_repaired() {
        let mut v = FORM
            .fields
            .iter()
            .map(|(_, s)| s.to_string())
            .collect::<Vec<_>>();
        assert!(apply(FORM.actions[1], &v).is_err());
        v[3] = r#"{"post":null}"#.into();
        let (out, _) = apply(FORM.actions[1], &v).unwrap();
        let r = rows(&out[2]).unwrap();
        assert_eq!(r[0]["source"], "arch");
        assert_eq!(r[0]["record"], "design");
        assert_eq!(r[1]["pose"], json!([4, 0, 1]));
        assert!(r[1]["source"].is_null());
    }
}

crate::place_form::declare_form!(
    "import_review",
    "Review model refresh",
    "Compare imported elements and repair local bindings before adopting a revision."
);
