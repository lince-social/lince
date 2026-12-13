//! Resolve examples under the original actor and Fiote scope. Only the
//! selected numeric rows, split assignments and class masks leave this Cell.
use super::*;
use nucleus::geist::Expr;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Example {
    binding: Revision,
    ticket: String,
    episode: u64,
    inputs: Vec<Expr>,
    #[serde(default)]
    targets: Vec<Expr>,
    correction: Option<Vec<f64>>,
    mask: Option<Vec<bool>>,
    split: Option<String>,
    #[serde(default)]
    note: String,
}

pub(in crate::geist) fn project(store: &Private, mut operation: Value) -> Result<Value, String> {
    let prepare = operation["Prepare"]
        .as_object_mut()
        .ok_or("Invalid training request")?;
    let examples: Vec<Example> =
        serde_json::from_value(prepare.remove("demonstrations").ok_or("Missing examples")?)
            .map_err(error)?;
    if examples.len() > 65_536 {
        return Err("Select at most 65536 recorded decisions".into());
    }
    let mut rows: Vec<Value> =
        serde_json::from_value(prepare.remove("rows").unwrap_or_else(|| json!([])))
            .map_err(error)?;
    let mut config = prepare
        .remove("config")
        .filter(|c| !c.is_null())
        .unwrap_or_else(|| json!({}));
    if !config.is_object() {
        return Err("Invalid training configuration".into());
    }
    let use_masks = examples.iter().any(|d| d.mask.is_some());
    let mut masks = vec![];
    if use_masks {
        if config["loss"] != "CrossEntropy"
            || config
                .get("masks")
                .is_some_and(|v| v.as_array().is_none_or(|m| !m.is_empty()))
        {
            return Err("Choose row masks with cross entropy".into());
        }
        for row in &rows {
            masks.push(vec![
                true;
                row["target"].as_array().ok_or("Missing target")?.len()
            ]);
        }
    }
    let mut used = Fields::new();
    let mut sources = Vec::with_capacity(examples.len());
    for d in examples {
        if d.note.len() > 4096 || d.correction.as_ref().is_some_and(Vec::is_empty) {
            return Err("Invalid example note or correction".into());
        }
        if used
            .insert(digest(&(&d.binding, &d.ticket))?, d.episode)
            .is_some_and(|old| old != d.episode)
        {
            return Err("A captured example cannot cross trajectory boundaries".into());
        }
        let trace = store
            .trace(&d.binding, &d.ticket)?
            .ok_or("Unknown demonstration")?;
        match trace.status.as_str() {
            "committed" | "passed" => {}
            "rejected" | "declined" if d.correction.is_some() => {}
            _ => return Err("Use a completed example or an explicit correction".into()),
        }
        if let Some(split) = d.split {
            if config["splits"].is_null() {
                config["splits"] = json!({})
            }
            let map = config["splits"]
                .as_object_mut()
                .ok_or("Invalid split assignments")?;
            if map
                .insert(d.episode.to_string(), json!(split))
                .is_some_and(|prior| prior != split)
            {
                return Err("Keep each episode in one split".into());
            }
        }
        let mut source = json!({
            "row": rows.len(), "binding": d.binding.uid, "revision": d.binding.revision,
            "ticket": d.ticket, "sequence": trace.sequence, "issued_at_ms": trace.issued_at_ms,
            "receipt": digest(&trace)?, "disposition": trace.status,
            "corrected": d.correction.is_some(), "note": d.note
        });
        let mut frame = Frame::new(
            trace.reads,
            json!({
                "event":trace.event,"effects":trace.effects,"requested":trace.decision.actions,
                "result":trace.decision.result,"status":trace.status,"reason":trace.reason,
                "sequence":trace.sequence,"issued_at_ms":trace.issued_at_ms
            }),
            trace.memory,
        );
        frame.model(trace.outputs);
        let mut eval = |e: &Expr| nucleus::geist::numeric(&frame.eval(e)?);
        let input = d
            .inputs
            .iter()
            .map(&mut eval)
            .collect::<Result<Vec<_>, _>>()?;
        let target = match d.correction {
            Some(ys) => ys,
            None => d
                .targets
                .iter()
                .map(&mut eval)
                .collect::<Result<Vec<_>, _>>()?,
        };
        if use_masks {
            let mask = d.mask.unwrap_or_else(|| vec![true; target.len()]);
            if mask.len() != target.len()
                || !mask.iter().any(|&ok| ok)
                || mask.iter().zip(&target).any(|(&ok, &v)| !ok && v != 0.)
            {
                return Err("Mask conflicts with the target".into());
            }
            masks.push(mask);
        }
        let row = json!({"episode":d.episode,"input":input,"target":target});
        source["row_sha256"] = json!(digest(&row)?);
        sources.push(source);
        rows.push(row);
    }
    if use_masks {
        config["masks"] = json!(masks)
    }
    // This is a receipt for a local projection, not an assertion that a
    // remote fit used it. Separate identical rows with different notes or
    // labels without disclosing either the ledger or its key to the worker.
    if !sources.is_empty() {
        let key = digest(&rows)?;
        let mut ledger = json!({"version":1,"rows":key,"config":digest(&config)?});
        ledger["sources"] = Value::Array(sources);
        let folder = store.0.join("portable-sources").join(key);
        archive::write(&folder.join(digest(&ledger)?), &ledger)?;
    }
    prepare.insert("rows".into(), Value::Array(rows));
    prepare.insert("config".into(), config);
    Ok(operation)
}
