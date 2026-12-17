use crate::place_form::Form;
use lince_world::region_clip::{Point, Prism, Triangle};
use serde_json::{Value, json};
const FORM: Form = Form {
    fields: &[
        (
            "Accepted products",
            r#"[{"id":"base","purpose":"appearance","faces":[[[-3,-2,0],[3,-2,0],[0,3,0]]],"splats":[[0,0,0],[2,0,0]]},{"id":"floor","purpose":"support","faces":[[[-3,-2,0],[3,-2,0],[0,3,0]]],"mount":"bench"}]"#,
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
            r#"[{"id":"home","purpose":"appearance","splats":[[-0.3,0,1],[0.3,0,1],[0,0.3,1],[0,0,1]],"faces":[[[-1,-1,1],[1,-1,1],[0,1,1]]]}]"#,
        ),
        ("Selected source object IDs (empty for all)", "[]"),
        ("Undo checkpoint", "null"),
        (
            "Priority inside replacement (candidate or accepted)",
            "candidate",
        ),
        ("Support probes [x,y]", "[[0,0],[1.1,0]]"),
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
        return Ok((
            next,
            "Preview cancelled. Candidate products retained.".into(),
        ));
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
    let reverse = match v.get(6).map(String::as_str).unwrap_or("candidate") {
        "candidate" => false,
        "accepted" => true,
        _ => return Err("Choose accepted or candidate priority.".into()),
    };
    let probes: Vec<[f64; 2]> = parse(v.get(7).map(String::as_str).unwrap_or("[]"))?;
    if probes.len() > 64 {
        return Err("At most 64 support probes".into());
    }
    let before = survey(&old, &probes)?;
    let mut levels = Vec::new();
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
        let replaced = policy[purpose] == "replace";
        let selected = ids.is_empty() || ids.iter().any(|s| s == id);
        let skip = reverse && replaced && new;
        let affected = new || (!reverse && selected && replaced);
        let identity = id.to_string();
        if affected {
            if let Some(faces) = row.get("faces") {
                let input: Vec<Triangle> =
                    serde_json::from_value(faces.clone()).map_err(|e| e.to_string())?;
                let mut output = Vec::new();
                let mut lineage = Vec::new();
                for (i, face) in input.into_iter().enumerate() {
                    let (inner, outer) = prism.cut(face);
                    let pieces = if skip {
                        Vec::new()
                    } else if new {
                        inner
                    } else {
                        outer
                    };
                    cut += pieces.len();
                    lineage.extend(std::iter::repeat_n(i, pieces.len()));
                    output.extend(pieces);
                }
                row["faces"] = json!(output);
                row["source_faces"] = json!(lineage);
            }
        }
        if let Some(s) = row.get("splats") {
            use lince_world::{
                math::{Quat, Vec3},
                splat::{Gaussian, ShCoeffs, build::reduce_masked},
            };
            let mut points: Vec<Point> =
                serde_json::from_value(s.clone()).map_err(|e| e.to_string())?;
            let keep = |p: Point| !skip && (!affected || prism.contains(p) == new);
            let count = points.len();
            points.retain(|&p| keep(p));
            masked += count - points.len();
            let mut current: Vec<_> = points
                .iter()
                .map(|&p| Gaussian {
                    pos: Vec3::from_array(p.map(|x| x as f32)),
                    rot: Quat::IDENTITY,
                    scale: Vec3::splat(0.02),
                    colour: [1.; 3],
                    opacity: 1.,
                    sh: ShCoeffs::NONE,
                })
                .collect();
            let mut generated = Vec::new();
            for _ in 0..6 {
                let n = current.len();
                current = reduce_masked(&current, |p| keep(p.as_dvec3().to_array()));
                generated.push(
                    current
                        .iter()
                        .map(|s| s.pos.as_dvec3().to_array())
                        .collect::<Vec<_>>(),
                );
                if current.len() <= 1 || current.len() >= n {
                    break;
                }
            }
            let counts: Vec<_> = generated.iter().map(Vec::len).collect();
            levels.push(format!("{identity} {} → {counts:?}", points.len()));
            row["splats"] = json!(points);
            row["coarse_splats"] = json!(generated[0]);
            row["generated_levels"] = json!(generated);
        } else if let Some(map) = row.as_object_mut() {
            map.remove("coarse_splats");
            map.remove("generated_levels");
        }
        // Accepted priority rejects the replacement as a whole. Keeping an
        // empty product would still attach its mount and expose its source ID.
        if skip {
            continue;
        }
        if new {
            row["composition_mode"] = policy[row["purpose"].as_str().unwrap_or_default()].clone();
        }
        products.push(row);
    }
    let after = survey(&products, &probes)?;
    if action == "Commit region" {
        next[0] = json!(products).to_string();
        next[5] = json!({"before":old,"after":products}).to_string();
        next[3] = "[]".into();
    }
    Ok((
        next,
        format!(
            "{} products, {cut} clipped faces and {masked} masked centres. Splat counts by source {levels:?}. Before {before}. After {after}.",
            products.len()
        ),
    ))
}
/// Count unmatched edges per purpose, and report actual support heights
/// under the same probes before and after clipping.
fn survey(products: &[Value], probes: &[[f64; 2]]) -> Result<String, String> {
    let mut edges = std::collections::BTreeMap::new();
    let mut support = vec![Vec::new(); probes.len()];
    let mut mounts = Vec::new();
    let key = |p: Point| p.map(|v| (v * 1e6).round() as i64);
    for row in products {
        let id = row["id"].as_str().unwrap_or_default();
        if let Some(mount) = row["mount"].as_str() {
            mounts.push((id, mount));
        }
        let Some(faces) = row.get("faces") else {
            continue;
        };
        let faces: Vec<Triangle> =
            serde_json::from_value(faces.clone()).map_err(|e| e.to_string())?;
        let purpose = row["purpose"].as_str().unwrap_or_default();
        for [a, b, c] in faces {
            for [u, v] in [[a, b], [b, c], [c, a]] {
                let (u, v) = (key(u), key(v));
                *edges.entry((purpose, u.min(v), u.max(v))).or_insert(0usize) += 1;
            }
            if purpose != "support" {
                continue;
            }
            let area = |x: Point, y: Point, z: Point| {
                (y[0] - x[0]) * (z[1] - x[1]) - (y[1] - x[1]) * (z[0] - x[0])
            };
            let d = area(a, b, c);
            if d.abs() < 1e-12 {
                continue;
            }
            for (i, &[x, y]) in probes.iter().enumerate() {
                let p = [x, y, 0.];
                let (u, v, t) = (area(p, b, c) / d, area(a, p, c) / d, area(a, b, p) / d);
                if u.min(v).min(t) >= -1e-9 {
                    support[i].push((id, u * a[2] + v * b[2] + t * c[2]));
                }
            }
        }
    }
    let open = edges.values().filter(|&&n| n == 1).count();
    Ok(format!(
        "{open} open edges, support heights {support:?}, mounts {mounts:?}"
    ))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cancelling_a_preview_preserves_inputs_and_the_previous_checkpoint() {
        let inputs: Vec<_> = FORM.fields.iter().map(|(_, s)| s.to_string()).collect();
        let (preview, report) = apply("Preview region", &inputs).unwrap();
        let (restored, _) = apply("Cancel preview", &preview).unwrap();
        assert_eq!(restored, inputs);
        assert_eq!(apply("Preview region", &restored).unwrap().1, report);
        let (committed, _) = apply("Commit region", &restored).unwrap();
        let (cancelled, _) = apply("Cancel preview", &committed).unwrap();
        let (undone, _) = apply("Undo replacement", &cancelled).unwrap();
        assert_eq!(
            parse::<Value>(&undone[0]).unwrap(),
            parse::<Value>(&inputs[0]).unwrap()
        );
    }

    #[test]
    fn priority_masks_every_level_and_support_replacement_is_independent() {
        let mut v: Vec<String> = FORM.fields.iter().map(|(_, s)| s.to_string()).collect();
        let mut original: Vec<Value> = parse(&v[0]).unwrap();
        let mut incoming: Vec<Value> = parse(&v[3]).unwrap();
        // Seed obsolete coarse levels and enough centres to reduce repeatedly.
        for row in [&mut original[0], &mut incoming[0]] {
            row["coarse_splats"] = json!([[0, 0, 99]]);
            row["generated_levels"] = json!([[[0, 0, 99]]]);
            let points: Vec<_> = (-12..=12).map(|i| [i as f64 / 8., 0., 0.]).collect();
            row["splats"] = json!(points);
        }
        v[0] = json!(original).to_string();
        v[3] = json!(incoming).to_string();
        let probes: Vec<[f64; 2]> = parse(&v[7]).unwrap();
        let baseline = survey(&original, &probes).unwrap();
        assert!(baseline.contains("6 open edges"));
        for priority in ["candidate", "accepted"] {
            v[6] = priority.into();
            let (out, _) = apply("Commit region", &v).unwrap();
            let products: Vec<Value> = parse(&out[0]).unwrap();
            assert_eq!(products[1], original[1]);
            assert_eq!(products.len(), if priority == "candidate" { 3 } else { 2 });
            for row in products.iter().filter(|p| p["purpose"] == "appearance") {
                let levels: Vec<Vec<Point>> =
                    serde_json::from_value(row["generated_levels"].clone()).unwrap();
                let fine: Vec<Point> = serde_json::from_value(row["splats"].clone()).unwrap();
                assert!(levels.len() > 1);
                assert_eq!(row["coarse_splats"], json!(levels[0]));
                for point in fine.iter().chain(levels.iter().rev().flatten()) {
                    assert_eq!(point[2], 0.);
                    if priority == "candidate" {
                        assert_eq!(point[0].abs() <= 1., row["id"] == "home");
                    }
                }
                if priority == "accepted" {
                    assert_eq!(fine.len(), 25);
                    assert_eq!(row["id"], "base");
                }
            }
            let after = survey(&products, &probes).unwrap();
            assert_eq!(
                after.split_once(", support").unwrap().1,
                baseline.split_once(", support").unwrap().1
            );
            let (undo, _) = apply("Undo replacement", &out).unwrap();
            assert_eq!(parse::<Vec<Value>>(&undo[0]).unwrap(), original);
        }
        // Keep the old appearance and replace only the support inside the prism.
        v[2] = json!({"appearance":"overlay","support":"replace"}).to_string();
        v[3] = json!([{"id":"raised","purpose":"support","mount":"stand",
            "faces":[[[-1,-1,1],[1,-1,1],[0,1,1]]]}])
        .to_string();
        for priority in ["candidate", "accepted"] {
            v[6] = priority.into();
            let (out, _) = apply("Commit region", &v).unwrap();
            let products: Vec<Value> = parse(&out[0]).unwrap();
            assert_eq!(products[0]["splats"], original[0]["splats"]);
            assert_eq!(products[1]["mount"], "bench");
            let after = survey(&products, &probes).unwrap();
            if priority == "candidate" {
                assert!(
                    after.contains(r#"support heights [[("raised", 1.0)], [("floor", 0.0)"#),
                    "{after}"
                );
            } else {
                assert_eq!(after, baseline);
            }
            let (undo, _) = apply("Undo replacement", &out).unwrap();
            let restored: Vec<Value> = parse(&undo[0]).unwrap();
            assert_eq!(survey(&restored, &probes).unwrap(), baseline);
            assert_eq!(restored, original);
        }
    }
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
