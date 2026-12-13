//! Page source declarations even when the implementing owner is offline.
//! The index describes how to resolve a call. It never grants a capability.
use super::*;
use serde::Deserialize;

pub(super) fn revision() -> &'static str {
    static REVISION: OnceLock<String> = OnceLock::new();
    REVISION.get_or_init(|| {
        digest(&(inventory(), handlers())).expect("serializable operation inventory")
    })
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Query {
    family: Option<String>,
    owner: Option<String>,
    member: Option<String>,
    inventory: Option<String>,
    offset: usize,
    limit: Option<usize>,
}

// Describe the actual container instead of presenting a nested parameter
// (e.g. a predicate) as an independently callable operation.
fn route(family: &str, owner: &str) -> Result<Value, String> {
    let (subject, address, change) = match owner {
        "engine" => (
            "native Record, Canvas or Program",
            "engine action with typed native arguments",
            "owner transaction or reviewed consequence",
        ),
        "protein" => (
            "readable Records",
            "Protein source, query and selected projection",
            "read only",
        ),
        "geist" => (
            "principal and behavior revision",
            "typed Geist request or permitted binding composition",
            "private revision, review, release and recovery",
        ),
        "desktop" => (
            "attached window, placement, component or control",
            "placement UID, part and semantic control key or live incarnation",
            "native owner transaction or scoped hold",
        ),
        "mobile" => (
            "attached screen or control",
            "app intent or control incarnation",
            "native intent or scoped hold",
        ),
        "services" => (
            "principal and service stream",
            "transport message or events cursor",
            "service receipt and stream release",
        ),
        "laboratory" => (
            "principal, job, workspace trial or immutable artifact",
            "job operation, study or private candidate",
            "job history, private fork or checked adoption",
        ),
        "design" => (
            "scene branch, head, selection and coordinate",
            "pinned scene and selection paths",
            "private trial, Keep, conflict-checked undo",
        ),
        _ => return Err("Missing source routing description".into()),
    };
    let container = match family {
        "engineering" | "engineering-edits" => "study.input.json",
        "site" => "site preview input.steps[].operation or continue operations[]",
        "site-edits" => "site",
        "jobs" => "train.operation",
        "methods" => "train.operation.Create.method",
        "model" => "model.task",
        "studies" => "study.method",
        "expressions" | "domains" | "runtimes" => "behavior draft",
        "triggers" | "inputs" | "karma" => "Karma Program",
        "orders" | "predicates" => "Protein query",
        "replies" => "events",
        _ => family,
    };
    Ok(
        json!({"subject":subject,"address":address,"container":container,
        "persistence":change,"owner_contract":{"do":"describe","owner":owner},
        "authority":"Resolve the concrete subject with offer before delegating. Check applies again at dispatch.",
        "constraints":"Use the live schema and offer for frame, range, units, physical fidelity and review.",
        "history":["history","replay","reconcile"],"execution":"unmeasured"}),
    )
}

pub(in crate::geist) fn page(args: Value) -> Result<Value, String> {
    let q: Query = if args.is_null() {
        Query::default()
    } else {
        serde_json::from_value(args).map_err(error)?
    };
    if q.inventory.as_deref().is_some_and(|v| v != revision()) {
        return Err("The operation inventory changed. Restart discovery".into());
    }
    if q.family
        .as_ref()
        .is_some_and(|f| inventory().get(f).is_none())
    {
        return Err("Unknown native family".into());
    }
    let limit = q.limit.unwrap_or(32).clamp(1, 128);
    let mut offset = 0;
    let mut entries = Vec::with_capacity(limit);
    let mut routes = Fields::new();
    let mut next = None;
    'families: for (name, family) in inventory().as_object().ok_or("Invalid native index")? {
        if q.family.as_ref().is_some_and(|v| v != name) {
            continue;
        }
        let owner = client(name)?;
        if q.owner.as_deref().is_some_and(|v| v != owner) {
            continue;
        }
        let fields = family["fields"]
            .as_object()
            .ok_or("Missing field declarations")?;
        for (member, args) in fields {
            if q.member.as_ref().is_some_and(|v| v != member) {
                continue;
            }
            if offset < q.offset {
                offset += 1;
                continue;
            }
            if entries.len() >= limit {
                next = Some(json!({"owner":q.owner,"family":q.family,"member":q.member,
                    "offset":offset,"limit":limit,"inventory":revision()}));
                break 'families;
            }
            if !routes.contains_key(name) {
                routes.insert(
                    name.clone(),
                    json!({"owner":owner,"source":family["declaration"],
                    "tag":family["tag"],"route":route(name,owner)?,"handlers":handlers()[owner]}),
                );
            }
            entries.push(
                json!({"key":digest(&(owner,name,member,1u32))?,"owner":owner,
                "family":name,"declaration":member,"fields":args,"version":1,
                "registration":family["registry"]==true}),
            );
            offset += 1;
        }
    }
    Ok(
        json!({"version":1,"owner":"native","inventory":revision(),"entries":entries,"routes":routes,
        "lifecycle":handlers()["shared"],"case_sources":handlers()["cases"],"next_query":next,
        "resolve":"Request coverage to reconcile these declarations against the current deployments."}),
    )
}
