use crate::place_form::Form;
use lince_world::region_clip::{Point, Prism, Triangle};
use serde_json::{Value, json};
const FORM: Form = Form {
    fields: &[
        (
            "Accepted products",
            r#"[{"id":"base","purpose":"appearance","faces":[[[-3,-2,0],[3,-2,0],[0,3,0]]],"splats":[[0,0,0],[2,0,0]],"coarse_splats":[[0,0,0],[2,0,0]]},{"id":"floor","purpose":"support","faces":[[[-3,-2,0],[3,-2,0],[0,3,0]]],"mount":"bench"}]"#,
        ),
        (
            "Footprint and vertical interval",
            r#"{"xy":[[-1,-1],[1,-1],[1,1],[-1,1]],"z":[-1,3]}"#,
        ),
        (
            "Replace, overlay or add per purpose",
            r#"{"appearance":"replace","support":"overlay"}"#,
        ),
        (
            "Candidate products",
            r#"[{"id":"home","purpose":"appearance","faces":[[[-1,-1,1],[1,-1,1],[0,1,1]]]}]"#,
        ),
        ("Selected source object IDs (empty for all)", "[]"),
        ("Undo checkpoint", "null"),
    ],
    actions: &[
        "Preview region",
        "Commit region",
        "Cancel preview",
        "Undo replacement",
    ],
    apply,
};
fn parse<T: serde::de::DeserializeOwned>(s: &str) -> Result<T, String> {
    serde_json::from_str(s).map_err(|e| e.to_string())
}
fn apply(action: &str, v: &[String]) -> Result<(Vec<String>, String), String> {
    let mut next = v.to_vec();
    if action == "Cancel preview" {
        next[3] = "[]".into();
        return Ok((next, "Pending products cleared.".into()));
    }
    if action == "Undo replacement" {
        let old: Value = parse(&v[5])?;
        if old["after"] != parse::<Value>(&v[0])? {
            return Err("The checkpoint does not match the current head".into());
        }
        next[0] = old["before"].to_string();
        next[5] = "null".into();
        return Ok((next, "Previous product set restored.".into()));
    }
    let sel: Value = parse(&v[1])?;
    let xy = serde_json::from_value(sel["xy"].clone()).map_err(|e| e.to_string())?;
    let [lo, hi]: [f64; 2] = serde_json::from_value(sel["z"].clone()).map_err(|e| e.to_string())?;
    let prism = Prism::new(xy, lo, hi)?;
    let policy: Value = parse(&v[2])?;
    let ids: Vec<String> = parse(&v[4])?;
    let old: Vec<Value> = parse(&v[0])?;
    let incoming: Vec<Value> = parse(&v[3])?;
    if incoming.is_empty() {
        return Err("Supply candidate products before committing a region".into());
    }
    for purpose in ["appearance", "support"] {
        if !matches!(
            policy[purpose].as_str(),
            Some("add" | "overlay" | "replace")
        ) {
            return Err(format!("Choose a policy for {purpose}"));
        }
        if policy[purpose] == "replace" && !incoming.iter().any(|x| x["purpose"] == purpose) {
            return Err(format!("Replacement lacks {purpose}"));
        }
    }
    let mut products = Vec::new();
    let mut cut = 0;
    let mut masked = 0;
    for (mut row, new) in old
        .iter()
        .cloned()
        .map(|v| (v, false))
        .chain(incoming.into_iter().map(|v| (v, true)))
    {
        let id = row["id"].as_str().ok_or("Missing product id")?;
        let purpose = row["purpose"].as_str().ok_or("Missing product purpose")?;
        let affected = (new || ids.is_empty() || ids.iter().any(|s| s == id))
            && (new || policy[purpose] == "replace");
        if affected {
            if let Some(faces) = row.get("faces") {
                let input: Vec<Triangle> =
                    serde_json::from_value(faces.clone()).map_err(|e| e.to_string())?;
                let mut output = Vec::new();
                let mut lineage = Vec::new();
                for (i, face) in input.into_iter().enumerate() {
                    let (inner, outer) = prism.cut(face);
                    let pieces = if new { inner } else { outer };
                    cut += pieces.len();
                    lineage.extend(std::iter::repeat_n(i, pieces.len()));
                    output.extend(pieces);
                }
                row["faces"] = json!(output);
                row["source_faces"] = json!(lineage);
            }
            for lod in ["splats", "coarse_splats"] {
                if let Some(s) = row.get(lod) {
                    let mut points: Vec<Point> =
                        serde_json::from_value(s.clone()).map_err(|e| e.to_string())?;
                    let before = points.len();
                    points.retain(|p| prism.contains(*p) == new);
                    masked += before - points.len();
                    row[lod] = json!(points);
                }
            }
        }
        if new {
            row["composition_mode"] = policy[row["purpose"].as_str().unwrap_or_default()].clone();
        }
        products.push(row);
    }
    if action == "Commit region" {
        next[0] = json!(products).to_string();
        next[5] = json!({"before":old,"after":products}).to_string();
        next[3] = "[]".into();
    }
    Ok((
        next,
        format!(
            "{} resulting products in source order, {cut} clipped faces, {masked} filtered splat centres across detail levels. Mesh boundaries remain open; mounts stay on source IDs.",
            products.len()
        ),
    ))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn coarse_and_fine_follow_same_region() {
        let v = FORM
            .fields
            .iter()
            .map(|(_, s)| s.to_string())
            .collect::<Vec<_>>();
        let (out, _) = apply(FORM.actions[1], &v).unwrap();
        let data: Vec<Value> = parse(&out[0]).unwrap();
        assert_eq!(data[0]["splats"], json!([[2., 0., 0.]]));
        assert_eq!(data[0]["splats"], data[0]["coarse_splats"]);
        assert_eq!(data[1]["mount"], "bench");
        assert_eq!(
            parse::<Value>(&apply(FORM.actions[3], &out).unwrap().0[0]).unwrap(),
            parse::<Value>(&v[0]).unwrap()
        );
    }
}

crate::place_form::declare_form!(
    "region_review",
    "Replace a place region",
    "Preview convex cuts by purpose, preserve source bindings and adopt a regional refinement."
);
