//! Human and machine reports from the same revision. Unknown execution counts
//! stay null until the isolated suite supplies actual owner receipts.
use super::*;

fn build_revision() -> Option<&'static str> {
    option_env!("LINCE_REVISION").or(option_env!("GIT_REVISION")).filter(|v|
        v.len() == 40 && v.bytes().all(|c| c.is_ascii_hexdigit()))
}

#[derive(Default, serde::Serialize)]
struct Scope {
    owners: Fields<usize>,
    operations: usize,
    described: usize,
    unavailable: usize,
    missing: usize,
    restrictions: usize,
}

pub(super) fn implementation(
    families: &Fields<Value>, extensions: &Fields<Value>, counts: &Counts,
) -> Result<Value, String> {
    let mut by_deployment: Fields<Scope> = Fields::new();
    let mut clients = BTreeSet::new();
    let mut unresolved = Vec::new();
    let mut unreviewed = Vec::new();
    for (family, row) in families {
        let owner = client(family)?;
        clients.insert(owner);
        let fields = inventory()[family]["fields"].as_object().ok_or("No native keys")?;
        let missing = row["unmatched"].as_array().ok_or("No mismatch report")?;
        let unavailable = row["status"] == "unavailable";
        if row["status"] != "described" {
            unresolved.push(json!({"family":family,"owner":owner,"status":row["status"],
                "ids":if unavailable {"see declared"} else {"see unmatched, additional, invalid and duplicate"}}));
        }
        let required = row["declared"].as_array().ok_or("Missing declared operations")?;
        if required.len() != fields.len() { return Err("Operation denominator changed".into()); }
        for member in required {
            let name = member.as_str().ok_or("Invalid native operation")?;
            for (client, backend) in route::deployments(owner, family, name) {
                let scope = by_deployment.entry(format!("{client}/{backend}")).or_default();
                *scope.owners.entry(owner.to_owned()).or_default() += 1;
                scope.operations += 1;
                scope.restrictions += usize::from(route::restriction(family,name).is_some());
                if unavailable {
                    scope.unavailable += 1;
                } else if missing.contains(member) {
                    scope.missing += 1;
                } else {
                    scope.described += 1;
                }
            }
        }
    }
    for (name, info) in extensions {
        if info["registration"] == "unreviewed" || info["status"] != "described" {
            unreviewed.push(name);
        }
    }
    let mut runtime = Fields::new();
    for family in ["runtimes","processors","conversions","methods","jobs","model","media-adapters",
        "form-ops","port-conversions","simulation","simulation-edits"] {
        let row = families.get(family).ok_or("Missing implementation family")?;
        runtime.insert(family.to_owned(),json!({"status":row["status"],"index":row["index"]}));
    }
    let connections = json!({
        "selection":{"discover":{"do":"discover","owner":"desktop","query":{"selected":true}},
            "next":"Use the selected UID and stable part from discovery. Read the subject and request an offer."},
        "laboratory":{"entry":"Rules and models","next":"Load an offer and choose a draft, preview, save and explicitly enable its revision."},
        "fiote":{"entry":"Authorized conversation","next":"Supply the approved revision in invoke. Provider registration and review stay with the operator."},
        "karma":{"entry":"Rule consequence","next":"Map declared readings and pass the authorized operation to a pinned revision.",
            "operations":{"do":"discover","owner":"native","query":{"family":"karma-actions"}}},
        "headless":{"entry":"lince geist --directory <scratch> --stream",
            "requests":["describe","discover","offer","validate","preview","install","change","invoke","history","replay"],
            "example":{"do":"invoke","binding":{"uid":"<saved uid>","revision":1},"ticket":"<fresh ticket>"}},
        "extensions":{"entry":"Local native handler with an active lease",
            "register":{"do":"register-owner","attachment":"<current attachment>","declaration":"<typed declaration>"},
            "discover":{"do":"discover","owner":"native","query":{"extension":"<owner>"}},
            "withdraw":{"do":"withdraw-owner","attachment":"<current attachment>","owner":"<owner>"}}
    });
    Ok(json!({
        "source":"compiled native declarations and current visible owner descriptions",
        "revision":build_revision(),"inventory":index::revision(),
        "working_changes":null,"working_changes_reason":"An isolated source report records the checkout and patch digest separately",
        "source_owners":clients.len(),"by_deployment":by_deployment,
        "scope":"Per-client/backend counts list supported source paths. One attached description does not verify all backends.",
        "dynamic":{"unreviewed":unreviewed, "evidence":"current authorized declarations only"},
        "counts":{"proposed":counts.declared,"described":counts.described,
            "implemented":null,"verified_fixture":null,"verified_target_scene":null,"unavailable_in_selected_model":null},
        "runtime":runtime,"entry_points":connections,
        "migration":{"from":"saved v1 draft","to":nucleus::geist::graph::FORMAT,
            "request":"migrate","implementation":"nucleus/src/geist/migration.rs::migrate",
            "result":"Review an inert candidate before switching. Legacy behavior remains unchanged."},
        "code":"See handlers by owner and routes on each discover page",
        "cases":{"index":"handlers.cases","operation_ids":"entries[].expected_cases",
            "suite":"crates/laboratory/tests/geist_product.py","owner_results":"coverage-cases.jsonl",
            "comparison":"operation-evidence.jsonl"},
        "open":{"descriptions":unresolved,
            "verification":"Every required positive and refusal path needs an independent receipt. Fixture, target scene and device status are separate."}
    }))
}
