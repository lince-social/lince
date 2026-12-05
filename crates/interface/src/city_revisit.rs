use crate::place_form::Form;
use lince_world::city_index::{City, Feature, encode};
use serde_json::{Value, json};
use std::{
    io::{BufRead, Write},
    path::Path,
};
const FORM: Form = Form {
    fields: &[
        ("City index path", ""),
        ("Source newline JSON [id,name,x,y] or fixture", "fixture"),
        ("Name prefix", "Lane 000"),
        ("Spatial box (source integers)", "[[0,0],[1000,1000]]"),
        ("Bookmarks", "[]"),
        ("Map directory pack", ""),
        (
            "Fine tile path and fallback path",
            r#"["12/2048/2048.pbf","8/128/128.pbf"]"#,
        ),
    ],
    actions: &[
        "Build new city index",
        "Find by name",
        "Find in box",
        "Bookmark first result",
        "Revisit bookmarks",
    ],
    apply,
};
fn apply(action: &str, v: &[String]) -> Result<(Vec<String>, String), String> {
    let path = Path::new(&v[0]);
    if action == "Build new city index" {
        let rows = if v[1] == "fixture" {
            (0..100_000)
                .map(|id| Feature {
                    id,
                    name: format!("Lane {id:05}"),
                    xy: [(id % 500) as i32 * 10, (id / 500) as i32 * 10],
                })
                .collect()
        } else {
            let f = std::fs::File::open(&v[1]).map_err(|e| e.to_string())?;
            if f.metadata().map_err(|e| e.to_string())?.len() > 32 << 20 {
                return Err("Source exceeds 32 MiB".into());
            }
            let mut rows = Vec::new();
            for line in std::io::BufReader::new(f).lines() {
                let (id, name, x, y): (u32, String, i32, i32) =
                    serde_json::from_str(&line.map_err(|e| e.to_string())?)
                        .map_err(|e| e.to_string())?;
                rows.push(Feature {
                    id,
                    name,
                    xy: [x, y],
                });
                if rows.len() > 250_000 {
                    return Err("Feature limit exceeded".into());
                }
            }
            rows
        };
        let n = rows.len();
        let bytes = encode(rows, || false)?;
        let dir = path
            .parent()
            .filter(|d| !d.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let mut file = tempfile::NamedTempFile::new_in(dir).map_err(|e| e.to_string())?;
        file.write_all(&bytes)
            .and_then(|_| file.as_file().sync_all())
            .map_err(|e| e.to_string())?;
        file.persist_noclobber(path).map_err(|e| e.to_string())?;
        return Ok((
            v.to_vec(),
            format!("Indexed {n} features in {} bytes.", bytes.len()),
        ));
    }
    let city = City::open(path)?;
    let mut next = v.to_vec();
    let mut saved: Vec<(u32, [i32; 2])> = serde_json::from_str(&v[4]).map_err(|e| e.to_string())?;
    let hits = match action {
        "Find in box" => {
            let [lo, hi]: [[i32; 2]; 2] = serde_json::from_str(&v[3]).map_err(|e| e.to_string())?;
            city.region(lo, hi, 20)?
        }
        "Revisit bookmarks" => {
            let mut found = Vec::new();
            for &(id, p) in &saved {
                let h = city
                    .region(p, p, 256)?
                    .into_iter()
                    .find(|h| h.id == id)
                    .ok_or_else(|| {
                        format!("Bookmark {id} moved or is absent; last position {p:?}")
                    })?;
                found.push(h);
            }
            found
        }
        _ => city.prefix(&v[2], 20)?,
    };
    if action == "Bookmark first result" {
        let h = hits.first().ok_or("No matching feature to bookmark")?;
        if !saved.iter().any(|(id, _)| *id == h.id) {
            if saved.len() >= 100 {
                return Err("Bookmark limit reached".into());
            }
            saved.push((h.id, h.xy));
            next[4] = json!(saved).to_string()
        }
    }
    let mut coverage = "Offline semantic index only".to_owned();
    if !v[5].is_empty() {
        let names: [String; 2] = serde_json::from_str(&v[6]).map_err(|e| e.to_string())?;
        coverage = "Fine and coarse tiles are both absent offline".into();
        for (i, t) in names.iter().enumerate() {
            if let Some(bytes) = lince_map::pack::read_tile(Path::new(&v[5]), t)? {
                coverage = format!(
                    "{} tile {t}, {} verified bytes",
                    if i == 0 { "Fine" } else { "Fallback" },
                    bytes.len()
                );
                break;
            }
        }
    }
    let results: Vec<Value> = hits.iter().map(|h| json!([h.id, h.xy])).collect();
    Ok((
        next,
        format!(
            "{} indexed features. {coverage}. Results (id, coordinate): {}",
            city.len(),
            json!(results)
        ),
    ))
}

crate::place_form::declare_form!(
    "city_revisit",
    "Find an offline city place",
    "Search a mapped feature index by name or bounds, bookmark a route and inspect offline tile coverage."
);
