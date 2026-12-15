//! A saved group contains a Protein expression, never an actor or a result
//! cache. Resolve the complete permitted set at observation, reservation
//! and dispatch, without letting the caller supply the membership payload.
use super::*;
use serde::Deserialize;
use std::collections::BTreeSet;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Subscription {
    query: protein::Protein,
    capacity: usize,
}

fn projection(value: &Value) -> Result<protein::Protein, String> {
    let Subscription { mut query, capacity } = serde_json::from_value(value.clone()).map_err(error)?;
    if !(1..=4095).contains(&capacity) || query.source != protein::Source::Record
        || query.aggregate.is_some() || query.limit.is_some()
        || query.include != Default::default() || query.fields.is_some()
    {
        return Err("Supply a Record filter with capacity 1 to 4095. The group owns its UID projection and completeness limit".into());
    }
    query.fields = Some(vec!["uid".into()]);
    query.limit = Some(capacity + 1);
    protein::validate(&query).map_err(error)?;
    Ok(query)
}

pub(super) async fn resolve(
    engine: &Engine, actor: Option<&str>, call: &Call,
) -> Result<Call, String> {
    let mut native = call.clone();
    if call.owner != "desktop" {
        return Ok(native);
    }
    let args = match call.member.as_str() {
        "bench/group" => &mut native.args,
        "bench/keep" if call.args.get("group_query").is_some() => &mut native.args["group_query"],
        _ => return Ok(native),
    };
    if args.get("_records").is_some() {
        return Err("Record membership is supplied by the authenticated query owner".into());
    }
    let Some(source) = args.get("subscription") else { return Ok(native) };
    let query = projection(source)?;
    let rows = protein::execute_for(&engine.store, &query, actor).await.map_err(error)?;
    if rows.len() >= query.limit.ok_or("Missing group capacity")? {
        return Err("The permitted query exceeds this group. Narrow the filter before granting the complete set".into());
    }
    let mut ids = BTreeSet::new();
    for row in rows {
        let uid = row["uid"].as_str().filter(|id| !id.is_empty() && id.len() <= 128)
            .ok_or("Missing Record identity in membership projection")?;
        ids.insert(uid.to_string());
    }
    args["_records"] = json!(ids);
    native.validate()?;
    Ok(native)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn record_subscription_reserves_a_sentinel_and_owns_its_projection() {
        let mut request = json!({"query":{"source":"record"},"capacity":27});
        let p = projection(&request).unwrap();
        assert_eq!(p.limit, Some(28));
        assert_eq!(p.fields, Some(vec![String::from("uid")]));
        request["query"]["limit"] = json!(1);
        assert!(projection(&request).is_err());
        request["query"] = json!({"source":"fact"});
        assert!(projection(&request).is_err());
    }
}
