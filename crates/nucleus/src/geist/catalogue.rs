//! Both editors project a Describe or Discover reply into editable calls. This
//! is not a grant. A chosen template still has to pass the owner's offer.
//! Never derive commands from arbitrary model output or a receipt.
use super::{Call, Request};
use serde_json::{Value, json};

#[derive(Clone, Default)]
pub struct Catalogue {
    pub choices: Vec<(String, Value)>,
    pub next: Option<Request>,
}

fn entries<'a>(v: &'a Value, name: &str) -> impl Iterator<Item = &'a Value> {
    v[name].as_array().into_iter().flatten()
}

impl Catalogue {
    fn push(&mut self, name: &str, call: Call) {
        if call.validate().is_ok() {
            let label = name
                .chars()
                .filter(|c| !c.is_control())
                .take(160)
                .collect::<String>();
            let title = if label.is_empty() || label == call.member {
                call.member.clone()
            } else {
                format!("{label} · {}", call.member)
            };
            self.choices.push((title, json!(call)));
        }
    }

    /// Validate a member of a native or extension catalogue without granting access.
    pub fn address(owner: &str, version: u64, entry: &Value) -> Option<Call> {
        let v = entry.get("call").unwrap_or(entry);
        if v.get("owner").is_some_and(|name| name != owner) {
            return None;
        }
        let member = v.as_str().or_else(|| v["member"].as_str())?;
        let call = Call {
            owner: owner.into(),
            member: member.into(),
            version: u32::try_from(match v.get("version") {
                Some(n) => n.as_u64()?,
                None => version,
            })
            .ok()?,
            subject: match v.get("subject") {
                Some(s) => s.as_str()?.to_owned(),
                None => String::new(),
            },
            part: match v.get("part") {
                Some(path) => serde_json::from_value(path.clone()).ok()?,
                None => vec![],
            },
            args: v["args"].clone(),
        };
        call.validate().ok()?;
        Some(call)
    }

    /// Some extensions enumerate native IDs independently of operation
    /// templates. A new subject cannot inherit another owner's arguments.
    pub fn select_subject(previous: &str, choice: &Value) -> Value {
        if choice.get("member").is_none()
            && choice["subject"].is_string()
            && let Ok(mut old) = serde_json::from_str::<Call>(previous)
            && choice["owner"] == old.owner.as_str()
            && old.part.is_empty()
        {
            old.subject = choice["subject"].as_str().unwrap_or_default().to_owned();
            return json!(old);
        }
        choice.clone()
    }

    pub fn tracks(request: &Request) -> bool {
        matches!(request, Request::Describe { .. } | Request::Discover { .. })
            || matches!(request,Request::Read{call} if call.owner=="laboratory" && call.member=="library")
    }

    pub fn from_reply(request: &Request, reply: &Value) -> Self {
        let mut menu = Self::default();
        let owner = match request {
            Request::Read { call } if call.owner == "laboratory" && call.member == "library" => {
                for row in entries(reply, "policies") {
                    if let Some(artifact) =
                        row["artifact"].as_str().filter(|_| row["present"] == true)
                    {
                        let display = row["identity"].as_str().unwrap_or("Imported");
                        let family = row["family"].as_str().unwrap_or_default();
                        let status = row["compatibility"].as_str().unwrap_or_default();
                        let short = artifact.chars().take(12).collect::<String>();
                        menu.choices.push((
                            format!("{display} · {family} · {short} · {status}"),
                            json!({"artifact":artifact,"shape":row["shape"]}),
                        ));
                    }
                }
                for row in entries(reply, "providers") {
                    if let Some(provider) = row["provider"]
                        .as_str()
                        .filter(|_| row["listener_matches"] == true)
                    {
                        menu.choices.push((
                            format!("Provider · {provider}"),
                            json!({"provider":provider}),
                        ));
                    }
                }
                if let Some(cursor) = reply["next"].as_str()
                    && (call.args.is_object() || call.args.is_null())
                {
                    let mut next = call.clone();
                    next.args["after"] = json!(cursor);
                    menu.next = Some(Request::Read { call: next });
                }
                return menu;
            }
            Request::Describe { owner: None, .. } => {
                for name in entries(reply, "owners").filter_map(Value::as_str) {
                    menu.choices.push((name.to_owned(), json!({"owner":name})));
                }
                return menu;
            }
            Request::Describe {
                owner: Some(owner), ..
            } => owner,
            Request::Discover { owner, query } => {
                let next = if reply["next_query"].is_object() {
                    Some(reply["next_query"].clone())
                } else if !reply["next"].is_null() && (query.is_null() || query.is_object()) {
                    let mut page = query.clone();
                    let key = if reply["next"].is_string() || query.get("after").is_some() {
                        "after"
                    } else {
                        "offset"
                    };
                    page[key] = reply["next"].clone();
                    Some(page)
                } else {
                    None
                };
                if let Some(page) = next.filter(|q| q != query) {
                    menu.next = Some(Request::Discover {
                        owner: owner.clone(),
                        query: page,
                    });
                }
                owner
            }
            _ => return menu,
        };
        if reply["owner"].as_str().is_some_and(|s| s != owner) {
            return Self::default();
        }
        let version = reply["version"].as_u64().unwrap_or(1);
        let call = |member: &str, subject: &str, args: Value| Call {
            owner: owner.clone(),
            member: member.to_owned(),
            subject: subject.to_owned(),
            version: u32::try_from(version).unwrap_or_default(),
            part: Vec::new(),
            args,
        };
        // Dynamic owners may publish a simple member name, its versioned
        // descriptor, or a fully addressed instance with native arguments.
        for entry in entries(reply, "members")
            .chain(entries(reply, "reads"))
            .chain(entries(reply, "items"))
        {
            if entry["manual"] == true {
                continue;
            }
            let name = entry["title"]
                .as_str()
                .or(entry["name"].as_str())
                .unwrap_or_default();
            if let Some(candidate) = Self::address(owner, version, entry)
                && !entries(reply, "interactive").any(|v| v == candidate.member.as_str())
            {
                menu.push(name, candidate);
            }
        }
        for row in entries(reply, "subjects") {
            if let Some(id) = row.as_str().or_else(|| row["subject"].as_str())
                && !id.is_empty()
                && id.len() <= 1024
                && !id.contains(char::is_control)
            {
                let label = row["title"].as_str().unwrap_or(id);
                menu.choices.push((
                    format!("Subject · {label}"),
                    json!({"owner":owner,"subject":id}),
                ));
            }
        }
        match owner.as_str() {
            "desktop" => menu.desktop(reply),
            "design" => {
                for branch in entries(reply, "branches").filter_map(Value::as_str) {
                    menu.push(branch, call("project", branch, Value::Null));
                }
            }
            "services" => {
                for stream in entries(reply, "items").filter_map(|item| item["subject"].as_str()) {
                    menu.push(stream, call("events", stream, json!({"after":0})));
                }
            }
            "laboratory" => {
                for worker in entries(reply, "workers").filter_map(Value::as_str) {
                    menu.push(
                        worker,
                        call(
                            "study",
                            "",
                            json!({"method":worker,"input":"","parameters":"","trust_local":false}),
                        ),
                    );
                }
                for job in reply
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|row| row["id"].as_str())
                {
                    menu.push(job, call("inspect", job, Value::Null));
                }
            }
            "protein" => {
                let record = matches!(request,Request::Discover{query,..} if query["source"].as_str().unwrap_or("record") == "record");
                if record {
                    for row in reply.as_array().into_iter().flatten() {
                        if let Some(uid) = row["uid"].as_str() {
                            menu.push(
                                row["name"].as_str().unwrap_or(uid),
                                call("record", uid, Value::Null),
                            );
                        }
                    }
                }
            }
            _ => {}
        }
        menu
    }

    fn desktop(&mut self, v: &Value) {
        let call = |member: &str, subject: &str| Call {
            owner: "desktop".into(),
            member: member.into(),
            subject: subject.into(),
            part: Vec::new(),
            version: 1,
            args: Value::Null,
        };
        for entry in entries(v, "items") {
            if let Ok(create) = serde_json::from_value::<Call>(entry["create"].clone())
                && create.owner == "desktop"
            {
                self.push(entry["name"].as_str().unwrap_or_default(), create);
            }
            if let Some(id) = entry["uid"].as_str() {
                self.push(entry["title"].as_str().unwrap_or(id), call("item", id));
            }
        }
        for window in entries(v, "windows") {
            if let Some(id) = window["uid"].as_str() {
                self.push(window["title"].as_str().unwrap_or(id), call("window", id));
            }
        }
        for command in entries(v, "commands") {
            if let Some(member) = command["member"].as_str() {
                self.push(command["name"].as_str().unwrap_or(member), call(member, ""));
            }
        }
        // The tagged enums are the native Workspace command definitions.
        // A partial template is intentionally visible for parameter editing.
        for family in ["workspace", "presentation", "component", "document"] {
            for variant in entries(&v[family], "oneOf").chain(entries(&v[family], "anyOf")) {
                if let Some(op) = variant["properties"]["op"]["const"].as_str() {
                    self.push("", call(&format!("{family}/{op}"), ""));
                }
            }
        }
        let Some(uid) = v["uid"].as_str() else { return };
        for c in entries(v, "controls") {
            let name = c["name"]
                .as_str()
                .or(c["role"].as_str())
                .unwrap_or("Control");
            let Ok(path) = serde_json::from_value::<Vec<String>>(c["part"].clone()) else {
                continue;
            };
            for member in
                std::iter::once("control").chain(entries(c, "members").filter_map(Value::as_str))
            {
                let mut candidate = call(member, uid);
                candidate.part = path.clone();
                candidate.args = match member {
                    "set" => json!({"fraction":[0.5,0.5]}),
                    "replace" | "insert" | "text" => json!({"text":""}),
                    "key" => json!({"symbol":0}),
                    "press" => json!({"point":[0,0]}),
                    "wheel" => json!({"steps":[0,1]}),
                    "hover" => json!({"inside":true}),
                    "hold" => json!({"point":[0,0],"travel":[0,0]}),
                    "drop" => json!({"target":null,"world":[0,0],"output":0}),
                    "paste" => json!({"mime":c["paste_types"][0],"bytes":[]}),
                    _ => Value::Null,
                };
                self.push(name, candidate);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn discovered_calls_keep_owner_revision_subject_and_query() {
        let req = Request::Discover {
            owner: "new-owner".into(),
            query: json!({"filter":"private","offset":2}),
        };
        let page = Catalogue::from_reply(
            &req,
            &json!({"version":3,"items":[
            {"call":{"member":"lift","subject":"part-a","part":["face"],"args":{"height":"0.125"}}},
            {"call":{"member":"act","owner":"another-owner"}},
            {"member":"grant","manual":true}
        ],"next":3}),
        );
        assert_eq!(page.choices.len(), 1);
        let call: Call = serde_json::from_value(page.choices[0].1.clone()).unwrap();
        assert_eq!(call.version, 3);
        assert_eq!(call.subject, "part-a");
        assert_eq!(call.part, ["face"]);
        assert_eq!(call.args["height"], "0.125");
        assert!(
            matches!(page.next,Some(Request::Discover{owner,query}) if owner=="new-owner" && query==json!({"filter":"private","offset":3}))
        );
        assert!(
            Catalogue::from_reply(&Request::List, &json!({"members":["grant"]}))
                .choices
                .is_empty()
        );
    }
}
