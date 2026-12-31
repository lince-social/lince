use serde_json::{Value, json};

pub const MAX_BYTES: usize = 131_072;
pub const MAX_DEPTH: usize = 32;
pub const MAX_VALUES: usize = 4_096;
pub const GROUP_MAX: usize = 128;
pub const SORTS_MAX: usize = 16;
pub const NEST_OFFERED: usize = 9;
pub const NEST_SHOWN: usize = 10;

pub const TOO_LARGE: &str = "Protein is too large";
pub const TOO_LARGE_EDIT: &str = "Protein is too large; the last edit was not applied";
pub const GROUP_FULL: &str = "Use at most 128 items in a group";
pub const MALFORMED: &str = "Protein is too large or malformed";

pub fn default_query() -> Value {
    json!({"source": "record", "where": [{"all": []}], "order": [], "include": {}, "fields": null, "aggregate": null, "limit": 100})
}

pub fn start(source: &str) -> Value {
    let mut q = default_query();
    q["source"] = json!(source);
    if matches!(source, "schedule" | "calendar") {
        q["where"] = json!([{"rolling_window": {"past_days": 0, "future_days": 30, "timezone": "UTC"}}, {"all": []}]);
        q["limit"] = Value::Null;
        if source == "schedule" {
            q["order"] = json!([{"desc": "#task"}]);
        }
    }
    if !has_limit(source) {
        q["limit"] = Value::Null;
    }
    q
}

pub const SOURCES: [&str; 20] = [
    "record",
    "promise",
    "decision",
    "fact",
    "concept",
    "lingua",
    "assertion",
    "transfer",
    "transfer_settlement_preview",
    "transfer_bulk_completion_preview",
    "auth",
    "karma",
    "karma_rule",
    "timeline",
    "calendar",
    "schedule",
    "entry",
    "frequency",
    "recurrence",
    "nearby",
];

pub const SORT_FIELDS: [&str; 11] = [
    "head",
    "body",
    "slug",
    "kind",
    "quantity",
    "concept_name",
    "assignee_name",
    "start_date",
    "due_date",
    "created_at",
    "updated_at",
];

pub const FIELDS: [&str; 29] = [
    "head",
    "body",
    "slug",
    "quantity",
    "concept",
    "assertions",
    "assignees",
    "estimate_min",
    "spent_seconds",
    "running_since",
    "work_logs",
    "unit",
    "organ",
    "concept_name",
    "created_at",
    "updated_at",
    "created_hlc",
    "start_date",
    "due_date",
    "facts",
    "promises",
    "links",
    "threads",
    "availability",
    "extension",
    "projected",
    "contact",
    "conversations",
    "reference_reads",
];

pub fn includes() -> [(&'static str, Value); 10] {
    [
        ("facts", json!({"limit": 10})),
        ("promises", json!({"state": []})),
        (
            "links",
            json!({"kinds": ["*"], "direction": "both", "depth": 1}),
        ),
        ("threads", json!({"messages_limit": 50})),
        ("availability", json!(true)),
        ("extension", json!({"namespace": "work"})),
        ("projection", json!({"at": ""})),
        ("contact", json!(true)),
        ("conversations", json!(true)),
        ("reference_reads", json!(true)),
    ]
}

pub fn filters(source: &str) -> &'static [&'static str] {
    match source {
        "record" => &[
            "text_contains",
            "kind_eq",
            "slug_eq",
            "uid_eq",
            "concept_in",
            "organ_eq",
            "file_origin_eq",
            "organ_in",
            "quantity_eq",
            "quantity_lt",
            "quantity_lte",
            "quantity_gt",
            "quantity_gte",
            "work_date",
            "relation",
            "under",
            "near",
        ],
        "promise" => &["state_in", "uid_eq"],
        "schedule" | "calendar" => &[
            "text_contains",
            "kind_eq",
            "slug_eq",
            "uid_eq",
            "record_eq",
            "quantity_eq",
            "quantity_lt",
            "quantity_lte",
            "quantity_gt",
            "quantity_gte",
        ],
        "decision" | "auth" | "frequency" | "nearby" => &[],
        "fact" => &[
            "record_eq",
            "at_since",
            "at_before",
            "classified_in",
            "cause_kind_eq",
            "concept_in",
        ],
        "timeline" => &["classified_in", "at_since", "at_before"],
        "entry" => &["record_eq", "classified_in"],
        "recurrence" => &["record_eq", "at_since", "at_before"],
        "karma_rule" => &["record_eq", "uid_eq"],
        "concept" => &["concept_in", "uid_eq", "slug_eq"],
        "lingua" => &["uid_eq", "slug_eq"],
        "assertion" => &["concept_in", "uid_eq"],
        "transfer_settlement_preview" => &["uid_eq", "quantity_eq"],
        "transfer_bulk_completion_preview" => &["uid_eq", "occurrence_in"],
        "karma" => &["kind_eq", "uid_eq", "slug_eq", "status_in"],
        _ => &[
            "uid_eq",
            "slug_eq",
            "concept_in",
            "record_eq",
            "state_in",
            "status_in",
            "viewer_role_in",
            "invitation_state_in",
            "person_eq",
            "unit_eq",
            "window_end_before",
            "window_end_after",
            "revision_eq",
            "revision_lt",
            "revision_lte",
            "revision_gt",
            "revision_gte",
        ],
    }
}

pub fn nested(source: &str) -> bool {
    matches!(source, "record" | "promise" | "transfer" | "karma")
}

pub fn sorts(source: &str) -> &'static [&'static str] {
    match source {
        "record" => &SORT_FIELDS,
        "schedule" => &["#task"],
        "transfer" => &["uid", "slug", "head", "revision", "status"],
        "karma" => &[
            "object_kind",
            "uid",
            "slug",
            "status",
            "created_at",
            "updated_at",
        ],
        _ => &[],
    }
}

pub fn groups(source: &str) -> &'static [&'static str] {
    match source {
        "record" => &["total", "kind", "concept"],
        "fact" => &[
            "total",
            "concept",
            "cause_kind",
            "classification",
            "day",
            "month",
        ],
        "timeline" => &["day", "month"],
        _ => &[],
    }
}

pub fn has_limit(source: &str) -> bool {
    !matches!(
        source,
        "auth"
            | "frequency"
            | "timeline"
            | "recurrence"
            | "transfer_settlement_preview"
            | "transfer_bulk_completion_preview"
    )
}

pub fn condition(key: &str) -> Value {
    let value = match key {
        "relation" => json!({"kind": "assigned-to", "direction": "out", "other": null}),
        "under" => json!({"record": "", "kind": "part-of", "include_self": false}),
        "work_date" => json!({"field": "due", "op": "eq", "value": ""}),
        "near" => json!({"of": "", "meters": 100}),
        "organ_in"
        | "state_in"
        | "occurrence_in"
        | "status_in"
        | "viewer_role_in"
        | "invitation_state_in" => json!([]),
        key if key.starts_with("revision_") => json!(0),
        key if key.starts_with("quantity_") => json!("0"),
        _ => json!(""),
    };
    json!({ key: value })
}

pub fn title(key: &str) -> String {
    match key {
        "head" => "Title".into(),
        "body" => "Description".into(),
        "uid" | "uid_eq" => "Identity".into(),
        "kind_eq" => "Kind".into(),
        "slug_eq" => "Slug".into(),
        "organ_eq" => "Organ".into(),
        "file_origin_eq" => "File origin".into(),
        "concept_in" => "Assertion".into(),
        "under" => "Within".into(),
        "all" => "All".into(),
        "any" => "Any".into(),
        "quantity_lt" => "Quantity <".into(),
        "quantity_lte" => "Quantity ≤".into(),
        "quantity_gt" => "Quantity >".into(),
        "quantity_gte" => "Quantity ≥".into(),
        "quantity_eq" => "Quantity =".into(),
        _ => {
            let value = key.replace('_', " ");
            let mut chars = value.chars();
            chars
                .next()
                .map(|c| c.to_uppercase().collect::<String>() + chars.as_str())
                .unwrap_or_default()
        }
    }
}

pub fn text(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

pub fn list(text: &str) -> Value {
    Value::Array(
        text.split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| json!(s))
            .collect(),
    )
}

fn bounded(v: &Value, depth: usize, count: &mut usize) -> bool {
    *count += 1;
    if depth > MAX_DEPTH || *count > MAX_VALUES {
        return false;
    }
    match v {
        Value::Array(values) => values.iter().all(|v| bounded(v, depth + 1, count)),
        Value::Object(values) => values.values().all(|v| bounded(v, depth + 1, count)),
        _ => true,
    }
}

pub fn storable(q: &Value) -> bool {
    serde_json::to_vec(q).is_ok_and(|bytes| bytes.len() <= MAX_BYTES)
        && bounded(q, 0, &mut 0)
        && q.is_object()
        && q["source"].is_string()
        && q["where"].is_array()
}

pub fn plain_records(q: &Value) -> bool {
    q["source"] == "record" && q["aggregate"].is_null()
}

fn normalize(v: &mut Value, key: &str) -> Result<(), String> {
    if let Value::String(text) = v {
        if matches!(
            key,
            "limit"
                | "depth"
                | "messages_limit"
                | "revision_eq"
                | "revision_lt"
                | "revision_lte"
                | "revision_gt"
                | "revision_gte"
                | "past_days"
                | "future_days"
        ) {
            *v = if text.trim().is_empty() && key == "limit" {
                Value::Null
            } else {
                json!(
                    text.trim()
                        .parse::<u64>()
                        .map_err(|_| format!("{} must be a whole number", title(key)))?
                )
            };
        } else if key == "meters" {
            let number = text
                .trim()
                .parse::<f64>()
                .map_err(|_| "Distance must be a number")?;
            if !number.is_finite() || number < 0.0 {
                return Err("Distance must be finite and nonnegative".into());
            }
            *v = json!(number);
        }
    }
    match v {
        Value::Array(values) => {
            for v in values {
                normalize(v, "")?;
            }
        }
        Value::Object(values) => {
            for (key, v) in values {
                normalize(v, key)?;
            }
        }
        _ => {}
    }
    Ok(())
}

fn required(v: &Value) -> Result<(), String> {
    if v.as_str().unwrap_or_default().trim().is_empty() {
        Err("Complete every condition before running or saving".into())
    } else {
        Ok(())
    }
}

fn complete(p: &Value, root: bool) -> Result<(), String> {
    let Some((key, v)) = p.as_object().and_then(|o| o.iter().next()) else {
        return Ok(());
    };
    match key.as_str() {
        "all" | "any" => {
            let children = v.as_array().map(Vec::as_slice).unwrap_or_default();
            if children.is_empty() && !root {
                return Err("Add a condition or remove the empty group".into());
            }
            for child in children {
                complete(child, false)?;
            }
        }
        "not" => complete(v, false)?,
        "relation" => {
            required(&v["kind"])?;
            if !v["other"].is_null() {
                required(&v["other"])?;
            }
        }
        "under" => {
            required(&v["record"])?;
            required(&v["kind"])?;
        }
        "work_date" => {
            if v["op"] != "exists" {
                required(&v["value"])?;
            }
        }
        "near" => required(&v["of"])?,
        "state_in"
        | "organ_in"
        | "occurrence_in"
        | "status_in"
        | "viewer_role_in"
        | "invitation_state_in" => {
            let values = v.as_array().map(Vec::as_slice).unwrap_or_default();
            if values.is_empty() {
                return Err("Add at least one value".into());
            }
            for value in values {
                required(value)?;
            }
        }
        "uid_eq" | "kind_eq" | "slug_eq" | "concept_in" | "text_contains" | "person_eq"
        | "unit_eq" | "window_end_before" | "window_end_after" | "at_since" | "at_before"
        | "classified_in" | "cause_kind_eq" | "record_eq" | "organ_eq" => required(v)?,
        _ => {}
    }
    Ok(())
}

fn options(q: &Value) -> Result<(), String> {
    let source = q["source"].as_str().unwrap_or_default();
    fn check(v: &Value, source: &str, seen: &mut Vec<String>) -> Result<(), String> {
        let Some((key, child)) = v.as_object().and_then(|o| o.iter().next()) else {
            return Err("Invalid condition".into());
        };
        match key.as_str() {
            "any" if !nested(source) => {
                return Err("This source supports All conditions only".into());
            }
            "all" | "any" => {
                for child in child.as_array().ok_or("Invalid group")? {
                    check(child, source, seen)?;
                }
            }
            "not" => {
                if !nested(source) {
                    return Err("This source does not support Not conditions".into());
                }
                check(child, source, seen)?;
            }
            _ => {
                let window = matches!(source, "schedule" | "calendar")
                    && matches!(key.as_str(), "projection_window" | "rolling_window");
                if !filters(source).contains(&key.as_str()) && !window {
                    return Err(format!(
                        "{} is not supported by {}",
                        title(key),
                        title(source)
                    ));
                }
                if !nested(source) {
                    if seen.contains(key) {
                        return Err(format!("Use one {} condition for this source", title(key)));
                    }
                    seen.push(key.clone());
                }
            }
        }
        Ok(())
    }
    let mut seen = Vec::new();
    for v in q["where"].as_array().ok_or("Missing filters")? {
        check(v, source, &mut seen)?;
    }
    for order in q["order"].as_array().into_iter().flatten() {
        if let Some(link) = order.get("link") {
            if source != "record" {
                return Err("Relation sorting requires Records".into());
            }
            required(&link["kind"])?;
        } else if let Some(field) = order.get("asc").or_else(|| order.get("desc")) {
            let field = field.as_str().unwrap_or_default();
            let assertion = matches!(source, "record" | "schedule")
                && field.starts_with('#')
                && field.len() > 1
                && field.len() <= 129;
            if !sorts(source).contains(&field) && !assertion {
                return Err("This sort property is not supported by the source".into());
            }
        }
    }
    let aggregate = &q["aggregate"];
    if !aggregate.is_null() {
        if !groups(source).contains(&aggregate["by"].as_str().unwrap_or_default()) {
            return Err("This grouping is not supported by the source".into());
        }
        if source == "timeline" && aggregate["op"] != "sum" {
            return Err("Timeline uses sums".into());
        }
        if !q["order"].as_array().is_none_or(Vec::is_empty) {
            return Err("Remove sorting when using aggregation; the backend orders groups".into());
        }
    }
    if source != "record" {
        if !q["fields"].is_null() {
            return Err("Selecting output fields requires Records".into());
        }
        if q["include"]
            .as_object()
            .is_some_and(|o| o.values().any(|v| !v.is_null() && v != &json!(false)))
        {
            return Err("Included data requires Records".into());
        }
    }
    if !has_limit(source) && !q["limit"].is_null() {
        return Err("This source does not support a row limit".into());
    }
    Ok(())
}

fn selection_path(predicate: &Value) -> Option<(&'static str, String)> {
    let (leaf, group, prefix) = match predicate.get("not") {
        Some(child) => (child, "all", "/not"),
        None => (predicate, "any", ""),
    };
    ["/kind_eq", "/concept_in", "/relation/kind", "/under/kind"]
        .into_iter()
        .find(|path| leaf.pointer(path).is_some())
        .map(|path| (group, format!("{prefix}{path}")))
}

fn combined_selection(group: &str, children: &[Value]) -> Option<Value> {
    let first = children.first()?;
    let (expected, path) = selection_path(first)?;
    if group != expected || children.len() < 2 {
        return None;
    }
    let mut result = first.clone();
    let mut values = Vec::new();
    for child in children {
        let token = child.pointer(&path)?.as_str()?;
        *result.pointer_mut(&path)? = json!(token);
        if result != *child {
            return None;
        }
        values.push(token);
    }
    *result.pointer_mut(&path)? = json!(values);
    Some(result)
}

fn selections(predicate: &mut Value, expand: bool) {
    if expand
        && let Some((group, path)) = selection_path(predicate)
        && let Some(slot) = predicate
            .pointer_mut(&path)
            .filter(|value| value.is_array())
    {
        let Value::Array(values) = slot.take() else {
            unreachable!()
        };
        let alternatives: Vec<Value> = values
            .into_iter()
            .map(|v| {
                let mut leaf = predicate.clone();
                *leaf.pointer_mut(&path).unwrap() = v;
                leaf
            })
            .collect();
        *predicate = json!({(group): alternatives});
        return;
    }
    if let Some(child) = predicate.get_mut("not") {
        selections(child, expand);
        return;
    }
    for key in ["all", "any"] {
        if let Some(children) = predicate.get_mut(key).and_then(Value::as_array_mut) {
            if !expand && let Some(selection) = combined_selection(key, children) {
                *predicate = selection;
                return;
            }
            for child in children {
                selections(child, expand);
            }
        }
    }
}

pub fn compile(q: &Value) -> Result<Value, String> {
    if !storable(q) {
        return Err(MALFORMED.into());
    }
    let mut q = q.clone();
    for predicate in q
        .get_mut("where")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
    {
        selections(predicate, true);
    }
    if !storable(&q) {
        return Err(TOO_LARGE.into());
    }
    normalize(&mut q, "")?;
    if let Some(root) = q["include"]["trail_root"].as_str() {
        if root.trim().is_empty() {
            if let Some(include) = q["include"].as_object_mut() {
                include.remove("trail_root");
            }
        } else {
            if !q["aggregate"].is_null() {
                return Err("Remove aggregation to follow a trail".into());
            }
            if q["include"]["links"].is_null() {
                q["include"]["links"] = json!({"kinds":["*"], "direction":"both", "depth":1});
            }
            if let Some(fields) = q["fields"].as_array_mut()
                && !fields.iter().any(|field| field == "links")
            {
                fields.push(json!("links"));
            }
        }
    }
    options(&q)?;
    if q["limit"].as_u64() == Some(0) {
        return Err("Limit must be positive; leave it blank for unlimited rows".into());
    }
    for p in q["where"].as_array().into_iter().flatten() {
        complete(p, true)?;
    }
    if q["order"].as_array().is_some_and(|o| o.len() > SORTS_MAX) {
        return Err("Use at most 16 sort rules".into());
    }
    Ok(q)
}

fn window(filter: &Value) -> bool {
    filter.get("projection_window").is_some() || filter.get("rolling_window").is_some()
}

pub fn shaped(mut q: Value) -> Value {
    let filters: Vec<Value> = q["where"].as_array().cloned().unwrap_or_default();
    let windows: Vec<Value> = filters.iter().filter(|f| window(f)).cloned().collect();
    let mut rest: Vec<Value> = filters.into_iter().filter(|f| !window(f)).collect();
    if q["source"] == "record" {
        for predicate in &mut rest {
            selections(predicate, false);
        }
    }
    if rest.len() != 1 || (rest[0].get("all").is_none() && rest[0].get("any").is_none()) {
        rest = vec![json!({ "all": rest })];
    }
    let mut all = windows;
    all.extend(rest);
    q["where"] = Value::Array(all);
    q
}

pub fn parent(path: &str) -> Option<(&str, usize)> {
    let (parent, last) = path.rsplit_once('/')?;
    Some((parent, last.parse().ok()?))
}

pub fn append(q: &mut Value, path: &str, value: Value) -> Result<(), &'static str> {
    if let Some(values) = q.pointer_mut(path).and_then(Value::as_array_mut) {
        if values.len() >= GROUP_MAX {
            return Err(GROUP_FULL);
        }
        values.push(value);
    }
    Ok(())
}

pub fn remove(q: &mut Value, path: &str, index: usize) {
    if let Some(values) = q.pointer_mut(path).and_then(Value::as_array_mut)
        && index < values.len()
    {
        values.remove(index);
    }
}

pub fn shift(q: &mut Value, path: &str, index: usize, forward: bool) -> Option<usize> {
    let values = q.pointer_mut(path).and_then(Value::as_array_mut)?;
    let next = if forward {
        index + 1
    } else {
        index.checked_sub(1)?
    };
    if next >= values.len() || index >= values.len() {
        return None;
    }
    values.swap(index, next);
    Some(next)
}

pub fn negate(q: &mut Value, path: &str) {
    if let Some(slot) = q.pointer_mut(path) {
        *slot = match slot.get("not") {
            Some(child) => child.clone(),
            None => json!({ "not": slot.take() }),
        };
    }
}

pub fn regroup(q: &mut Value, path: &str, any: bool) {
    if let Some(slot) = q.pointer_mut(path) {
        let children = slot
            .get("all")
            .or_else(|| slot.get("any"))
            .cloned()
            .unwrap_or_else(|| json!([]));
        *slot = if any {
            json!({ "any": children })
        } else {
            json!({ "all": children })
        };
    }
}

pub fn included(q: &Value, key: &str) -> bool {
    let v = &q["include"][key];
    !v.is_null() && v != &json!(false)
}

pub fn include(q: &mut Value, key: &str, template: &Value) {
    let on = included(q, key);
    if !q["include"].is_object() {
        q["include"] = json!({});
    }
    q["include"][key] = match (on, template.is_boolean()) {
        (true, true) => json!(false),
        (true, false) => Value::Null,
        (false, _) => template.clone(),
    };
}

pub const COLUMNS: usize = 64;

pub const VALUE_CHARS: usize = 512;
pub fn shown(v: &Value) -> (String, bool) {
    let full = text(v);
    match full.char_indices().nth(VALUE_CHARS) {
        Some((at, _)) => (full[..at].to_string(), true),
        None => (full, false),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_trail_adds_links_and_keeps_the_origin_and_limit() {
        let mut q = default_query();
        q["where"] = json!([{"all":[{"file_origin_eq":"institute"}]}]);
        q["fields"] = json!(["head"]);
        q["include"]["trail_root"] = json!("philosophy");
        let trail = compile(&q).unwrap();
        assert_eq!(trail["where"], q["where"]);
        assert_eq!(trail["limit"], 100);
        assert_eq!(trail["fields"], json!(["head", "links"]));
        assert_eq!(trail["include"]["links"]["kinds"], json!(["*"]));
        q["include"]["trail_root"] = json!(" ");
        assert_eq!(compile(&q).unwrap()["include"], json!({}));
    }

    #[test]
    fn a_new_protein_compiles_and_each_source_starts_as_it_offers() {
        let q = default_query();
        assert_eq!(compile(&q), Ok(q.clone()));
        for source in SOURCES {
            let q = start(source);
            assert_eq!(q["source"], source);
            assert!(compile(&q).is_ok(), "{source}: {:?}", compile(&q));
            assert_eq!(
                q["limit"].is_null(),
                !has_limit(source) || matches!(source, "calendar" | "schedule"),
                "{source}"
            );
        }
        assert_eq!(start("schedule")["order"], json!([{"desc": "#task"}]));
        assert_eq!(
            start("calendar")["where"][0]["rolling_window"]["future_days"],
            30
        );
    }

    #[test]
    fn numbers_typed_as_text_become_numbers_or_name_the_problem() {
        let mut q = default_query();
        q["limit"] = json!(" 25 ");
        assert_eq!(compile(&q).map(|c| c["limit"].clone()), Ok(json!(25)));
        q["limit"] = json!("");
        assert_eq!(
            compile(&q).map(|c| c["limit"].clone()),
            Ok(Value::Null),
            "blank means unlimited"
        );
        q["limit"] = json!("many");
        assert_eq!(compile(&q), Err("Limit must be a whole number".into()));
        q["limit"] = json!("0");
        assert_eq!(
            compile(&q),
            Err("Limit must be positive; leave it blank for unlimited rows".into())
        );
        q["limit"] = json!(100);
        q["where"] = json!([{"all": [{"near": {"of": "r_home", "meters": "12.5"}}]}]);
        assert_eq!(
            compile(&q).map(|c| c["where"][0]["all"][0]["near"]["meters"].clone()),
            Ok(json!(12.5))
        );
        q["where"][0]["all"][0]["near"]["meters"] = json!("far");
        assert_eq!(compile(&q), Err("Distance must be a number".into()));
        q["where"][0]["all"][0]["near"]["meters"] = json!("-1");
        assert_eq!(
            compile(&q),
            Err("Distance must be finite and nonnegative".into())
        );
        q["where"] = json!([{"all": []}]);
        q["include"] = json!({"links": {"kinds": ["*"], "direction": "both", "depth": "two"}});
        assert_eq!(compile(&q), Err("Depth must be a whole number".into()));
    }

    #[test]
    fn unfinished_conditions_are_named_before_running() {
        let with = |item: Value| {
            let mut q = default_query();
            q["where"] = json!([{ "all": [item] }]);
            compile(&q).err()
        };
        let incomplete = Some("Complete every condition before running or saving".to_string());
        for key in [
            "text_contains",
            "kind_eq",
            "slug_eq",
            "uid_eq",
            "concept_in",
            "organ_eq",
            "work_date",
            "under",
            "near",
        ] {
            assert_eq!(with(condition(key)), incomplete, "{key}");
        }
        assert_eq!(
            with(condition("relation")),
            None,
            "a new relation is complete: assigned-to, any target"
        );
        assert_eq!(
            with(json!({"relation": {"kind": "assigned-to", "direction": "out", "other": ""}})),
            incomplete,
            "a specific target needs its Record"
        );
        assert_eq!(
            with(json!({"work_date": {"field": "due", "op": "exists", "value": ""}})),
            None,
            "Exists ignores the date"
        );
        assert_eq!(
            with(condition("organ_in")),
            Some("Add at least one value".into())
        );
        assert_eq!(
            with(json!({"all": []})),
            Some("Add a condition or remove the empty group".into())
        );
        assert_eq!(with(json!({"not": {"kind_eq": " "}})), incomplete);
        assert_eq!(with(json!({"kind_eq": "plain"})), None);
        assert_eq!(
            with(condition("quantity_eq")),
            None,
            "a quantity starts at 0"
        );
        let mut q = default_query();
        q["order"] = Value::Array((0..17).map(|_| json!({"asc": "head"})).collect());
        assert_eq!(compile(&q), Err("Use at most 16 sort rules".into()));
    }

    #[test]
    fn a_source_refuses_what_it_does_not_offer() {
        let on = |source: &str, f: &dyn Fn(&mut Value)| {
            let mut q = start(source);
            f(&mut q);
            compile(&q).err().unwrap_or_default()
        };
        assert_eq!(
            on("fact", &|q| q["where"] = json!([{"any": []}])),
            "This source supports All conditions only"
        );
        assert_eq!(
            on("fact", &|q| q["where"] =
                json!([{"all": [{"not": {"record_eq": "r_a"}}]}])),
            "This source does not support Not conditions"
        );
        assert_eq!(
            on("fact", &|q| q["where"] =
                json!([{"all": [{"kind_eq": "plain"}]}])),
            "Kind is not supported by Fact"
        );
        assert_eq!(
            on(
                "fact",
                &|q| q["where"] = json!([{"all": [{"record_eq": "r_a"}, {"record_eq": "r_b"}]}])
            ),
            "Use one Record eq condition for this source"
        );
        assert_eq!(
            on("fact", &|q| q["order"] =
                json!([{"link": {"kind": "blocks", "higher": "from"}}])),
            "Relation sorting requires Records"
        );
        assert_eq!(
            on("record", &|q| q["order"] = json!([{"asc": "uid"}])),
            "This sort property is not supported by the source"
        );
        assert_eq!(
            on("record", &|q| q["order"] = json!([{"desc": "#task"}])),
            "",
            "a numeric assertion sorts Records"
        );
        assert_eq!(
            on("record", &|q| q["aggregate"] =
                json!({"op": "count", "by": "day"})),
            "This grouping is not supported by the source"
        );
        assert_eq!(
            on("timeline", &|q| q["aggregate"] =
                json!({"op": "count", "by": "day"})),
            "Timeline uses sums"
        );
        assert_eq!(
            on("record", &|q| {
                q["aggregate"] = json!({"op": "count", "by": "kind"});
                q["order"] = json!([{"asc": "head"}]);
            }),
            "Remove sorting when using aggregation; the backend orders groups"
        );
        assert_eq!(
            on("fact", &|q| q["fields"] = json!(["head"])),
            "Selecting output fields requires Records"
        );
        assert_eq!(
            on("fact", &|q| q["include"] = json!({"facts": {"limit": 10}})),
            "Included data requires Records"
        );
        assert_eq!(
            on("fact", &|q| q["include"] =
                json!({"availability": false, "facts": null})),
            "",
            "data switched off is not included"
        );
        assert_eq!(
            on("timeline", &|q| q["limit"] = json!(10)),
            "This source does not support a row limit"
        );
        assert_eq!(
            on("record", &|q| q["where"] = json!(["kind"])),
            "Invalid condition"
        );
        assert_eq!(
            on("record", &|q| q["where"] = json!([{"all": 1}])),
            "Invalid group"
        );
        assert_eq!(
            on("calendar", &|_| {}),
            "",
            "a schedule window is no condition of its own"
        );
    }

    #[test]
    fn a_draft_too_large_is_not_kept() {
        let mut q = default_query();
        assert!(storable(&q));
        q["where"] = json!([{"all": [{"text_contains": "x".repeat(MAX_BYTES)}]}]);
        assert!(!storable(&q));
        assert_eq!(compile(&q), Err(MALFORMED.into()));
        let mut deep = json!({"kind_eq": "plain"});
        for _ in 0..40 {
            deep = json!({ "all": [deep] });
        }
        q["where"] = json!([deep]);
        assert!(!storable(&q), "nested deeper than 32 levels");
        q["where"] = json!([{"all": (0..5_000).map(|_| json!(1)).collect::<Vec<_>>()}]);
        assert!(!storable(&q), "more than 4,096 values");
        assert!(
            !storable(&json!({"where": []}))
                && !storable(&json!({"source": "record"}))
                && !storable(&json!([])),
            "a source and its filters"
        );
    }

    #[test]
    fn the_forms_buttons_edit_the_draft_by_path() {
        let mut q = default_query();
        assert_eq!(
            append(&mut q, "/where/0/all", condition("text_contains")),
            Ok(())
        );
        assert_eq!(append(&mut q, "/where/0/all", condition("kind_eq")), Ok(()));
        assert_eq!(
            q["where"][0]["all"],
            json!([{"text_contains": ""}, {"kind_eq": ""}])
        );
        assert_eq!(shift(&mut q, "/where/0/all", 0, true), Some(1));
        assert_eq!(
            shift(&mut q, "/where/0/all", 1, true),
            None,
            "moves stop at the ends"
        );
        assert_eq!(shift(&mut q, "/where/0/all", 0, false), None);
        assert_eq!(q["where"][0]["all"][0], json!({"kind_eq": ""}));
        negate(&mut q, "/where/0/all/0");
        assert_eq!(q["where"][0]["all"][0], json!({"not": {"kind_eq": ""}}));
        negate(&mut q, "/where/0/all/0");
        assert_eq!(q["where"][0]["all"][0], json!({"kind_eq": ""}));
        regroup(&mut q, "/where/0", true);
        assert!(q["where"][0]["any"].is_array() && q["where"][0].get("all").is_none());
        regroup(&mut q, "/where/0", false);
        remove(&mut q, "/where/0/all", 1);
        remove(&mut q, "/where/0/all", 9);
        assert_eq!(q["where"][0]["all"], json!([{"kind_eq": ""}]));
        for _ in 0..GROUP_MAX - 1 {
            assert_eq!(
                append(&mut q, "/where/0/all", json!({"kind_eq": "x"})),
                Ok(())
            );
        }
        assert_eq!(
            append(&mut q, "/where/0/all", json!({"kind_eq": "x"})),
            Err(GROUP_FULL),
            "PC17"
        );
        let all = includes();
        include(&mut q, "facts", &all[0].1);
        include(&mut q, "contact", &all[7].1);
        assert!(included(&q, "facts") && included(&q, "contact") && !included(&q, "links"));
        include(&mut q, "facts", &all[0].1);
        include(&mut q, "contact", &all[7].1);
        assert_eq!(
            (
                q["include"]["facts"].clone(),
                q["include"]["contact"].clone()
            ),
            (Value::Null, json!(false))
        );
        assert_eq!(parent("/where/0/all/3"), Some(("/where/0/all", 3)));
        assert_eq!(parent("/limit"), None);
    }

    #[test]
    fn a_stored_query_is_shaped_under_one_root_group() {
        let flat = shaped(
            json!({"source": "record", "where": [{"kind_eq": "plain"}, {"quantity_gt": "0"}]}),
        );
        assert_eq!(
            flat["where"],
            json!([{"all": [{"kind_eq": "plain"}, {"quantity_gt": "0"}]}])
        );
        let grouped = json!({"source": "record", "where": [{"any": [{"kind_eq": "plain"}]}]});
        assert_eq!(shaped(grouped.clone()), grouped, "one root group stays");
        let windowed = shaped(
            json!({"source": "schedule", "where": [{"text_contains": "tea"}, {"rolling_window": {"past_days": 0, "future_days": 7, "timezone": "UTC"}}]}),
        );
        assert_eq!(
            windowed["where"],
            json!([{"rolling_window": {"past_days": 0, "future_days": 7, "timezone": "UTC"}}, {"all": [{"text_contains": "tea"}]}])
        );
        assert_eq!(
            shaped(json!({"source": "record"}))["where"],
            json!([{"all": []}])
        );
    }

    #[test]
    fn names_and_values_read_as_the_form_writes_them() {
        assert_eq!(
            SOURCES.iter().map(|s| title(s)).collect::<Vec<_>>()[..5],
            ["Record", "Promise", "Decision", "Fact", "Concept"]
        );
        assert_eq!(
            title("transfer_settlement_preview"),
            "Transfer settlement preview"
        );
        assert_eq!(
            filters("record")
                .iter()
                .map(|f| title(f))
                .collect::<Vec<_>>()[..5],
            ["Text contains", "Kind", "Slug", "Identity", "Assertion"]
        );
        assert_eq!(
            (
                title("quantity_lte"),
                title("under"),
                title("due_date"),
                title("uid")
            ),
            (
                "Quantity ≤".to_string(),
                "Within".to_string(),
                "Due date".to_string(),
                "Identity".to_string()
            )
        );
        assert_eq!(list(" a, b ,, c "), json!(["a", "b", "c"]));
        assert_eq!(
            (
                text(&Value::Null),
                text(&json!("tea")),
                text(&json!(2.5)),
                text(&json!(["a"]))
            ),
            (
                String::new(),
                "tea".to_string(),
                "2.5".to_string(),
                "[\"a\"]".to_string()
            )
        );
        let long = json!("é".repeat(600));
        let (cut, was) = shown(&long);
        assert!(was && cut.chars().count() == VALUE_CHARS);
        assert_eq!(shown(&json!("short")), ("short".to_string(), false));
        assert!(plain_records(&default_query()) && !plain_records(&start("fact")));
    }
}
