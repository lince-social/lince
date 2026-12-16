//! Selection shortcuts use the same requests as Laboratory. The editor
//! displays only the chosen page. Authority and lifecycle stay with Cell.
use super::*;

pub(super) fn tools(w: &mut World, p: NodeIdx, e: Editor, reads: Value) {
    let mut targets = Vec::new();
    for (key, observe, find) in [
        ("selection", "Observe", "Behaviors on this item"),
        ("record", "Observe Record", "Behaviors on this Record"),
    ] {
        let Some(call) = reads.get(key).filter(|v| v["subject"].is_string()) else {
            continue;
        };
        let call = call.clone();
        let row = look::wrap_row(w, p);
        let subject = call["subject"].clone();
        let owner = call["owner"].clone();
        e.command(w, row, observe, move |_| {
            Ok(json!({"do":"read","call":call}))
        });
        // Record edits are owned by Engine, while readings use Protein.
        let mut searches = vec![(owner, find)];
        if key == "record" {
            searches.push((json!("engine"), "Record edits"));
        }
        for (owner, label) in searches {
            let selection = json!({"owner":owner,"subject":subject});
            targets.push(selection.clone());
            e.command(w, row, label, move |_| {
                Ok(json!({"do":"find","query":"","selection":selection}))
            });
        }
    }
    if targets.is_empty() {
        look::paragraph(
            w,
            p,
            look::SMALL,
            look::MUTED,
            "This selection has no readable identity yet. Browse available owners below.",
        );
        return;
    }
    w.effect(move |w| {
        let reply = w.get(e.reply);
        let selection = &reply["selection"];
        if !targets.iter().any(|target| {
            target["owner"] == selection["owner"] && target["subject"] == selection["subject"]
        }) {
            return;
        }
        let Some(items) = reply["items"].as_array() else {
            return;
        };
        if items.is_empty() {
            look::paragraph(
                w,
                p,
                look::SMALL,
                look::MUTED,
                "No saved behaviors on this page.",
            );
        }
        for item in items {
            let status = item["status"].as_str().unwrap_or("unavailable");
            let binding = &item["binding"];
            let latest = if item["pending"].is_string() {
                " · decision pending"
            } else {
                ""
            };
            look::paragraph(
                w,
                p,
                look::SMALL,
                look::INK,
                &format!(
                    "{} · {} · revision {}{}\n{} readings · {} actions · {} roles · {} decisions",
                    item["name"].as_str().unwrap_or("Behavior"),
                    status,
                    binding["revision"],
                    latest,
                    item["inputs"],
                    item["outputs"],
                    item["roles"],
                    item["sequence"]
                ),
            );
            let row = look::wrap_row(w, p);
            for (label, request) in [
                ("Inspect behavior", "inspect"),
                ("Decision history", "history"),
            ] {
                let binding = binding.clone();
                e.command(w, row, label, move |_| {
                    Ok(json!({"do":request,"binding":binding}))
                });
            }
            if status == "enabled" || status == "paused" {
                let row = look::wrap_row(w, p);
                let toggle = if status == "enabled" {
                    ("Pause here", "pause")
                } else {
                    ("Resume here", "resume")
                };
                for (label, change) in [toggle, ("Release control", "release")] {
                    let binding = binding.clone();
                    e.command(w, row, label, move |_| {
                        Ok(json!({"do":"change","binding":binding,"change":change}))
                    });
                }
            }
        }
        if let Some(next) = reply["next"].as_str() {
            let mut page = selection.clone();
            page["after"] = json!(next);
            e.command(w, p, "More on this selection", move |_| {
                Ok(json!({"do":"find","query":"","selection":page}))
            });
        }
    });
}
