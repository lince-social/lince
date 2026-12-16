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

// These Desktop families have a direct family/member address. Nested
// parameters, control sites and store registrations are not operations.
// Member names always come from the owner, never from a model response.
const NAMED: &[&str] = &[
    "desktop-preferences", "desktop-opening", "desktop-mode", "desktop-session",
    "board-arrangement", "topology", "area-drawing",
    "insight", "insight-control", "insight-panel", "insight-update",
];
const TAGGED: &[&str] = &["studio", "controller"];
const MEDIA: &[&str] = &["media-request", "speech", "video", "call", "call-start"];
const LISTED: &[&str] = &[
    "fiote-voice", "simulation-native", "simulation-command", "controller-file", "controller-service",
    "space-configuration", "space-map", "space-navigation", "space-view",
    "sync-request", "sync-directory", "sync-blob", "sync-offer", "sync-plugin",
    "sync-organ", "sync-location", "sync-transfer", "sync-workspace",
];

fn listed_args(description: &Value, family: &str, member: &str) -> Value {
    // The owner publishes only argument *names* here. Do not seed a draft
    // with current settings, credentials, device IDs or a private selector.
    let names = |fields: &Value| {
        let mut result = json!({});
        for key in fields.as_object().into_iter().flat_map(|map| map.keys()).take(128) {
            result[key] = Value::Null;
        }
        result
    };
    match (family, member) {
        ("controller-file" | "controller-service", _) =>
            skeleton(&description["studio_address"][family], &mut 128),
        ("simulation-command", _) =>
            json!({"command":{(member):names(&description["simulation_payloads"][member])}}),
        ("sync-request", "Watch") => json!({"page":null}),
        ("sync-request", "Access") => Value::Null,
        ("sync-request", _) => json!({"command":null,"args":{}}),
        ("sync-workspace", "Capture") => json!({}),
        ("space-configuration", "Refresh") | ("space-map" | "space-navigation", "Load")
        | ("space-view", "Feed" | "Paint") => json!({}),
        _ if family.starts_with("space-") => {
            let fields = &description["space_arguments"][family][member];
            if fields.as_object().is_some_and(|m| !m.is_empty()) { names(fields) } else { Value::Null }
        }
        _ => Value::Null,
    }
}

// A template only carries the editable shape. Required references and
// numbers must be supplied from the current offer or explicitly authored.
fn skeleton(schema: &Value, remaining: &mut usize) -> Value {
    if *remaining == 0 { return Value::Null; }
    *remaining -= 1;
    match schema["type"].as_str() {
        Some("array") => {
            let mut items = Vec::new();
            for item in entries(schema,"prefixItems").take(32) {
                items.push(skeleton(item,remaining));
            }
            Value::Array(items)
        }
        Some("object") => {
            let mut args = json!({});
            for key in entries(schema,"required").filter_map(Value::as_str).take(128) {
                if *remaining==0 { break; }
                args[key] = skeleton(&schema["properties"][key],remaining);
            }
            args
        }
        Some("string") => json!(""),
        _ => Value::Null,
    }
}

impl Catalogue {
    fn desktop_alias(&mut self, family: &str, member: &str, uid: &str, args: Value) {
        if member.is_empty() || member.contains('/') || member.chars().any(char::is_control) {
            return;
        }
        let subject = if family == "topology" && member == "undo" {
            "global-scene-history"
        } else {
            uid
        };
        self.push("", Call {
            owner: "desktop".into(), member: format!("{family}/{member}"),
            version: 1, subject: subject.to_owned(), part: Vec::new(), args,
        });
    }

    fn desktop_templates(&mut self, description: &Value, uid: &str) {
        for &family in NAMED.iter().chain(TAGGED).chain(MEDIA).chain(LISTED) {
            let spec = &description[family];
            if LISTED.contains(&family) {
                for member in spec.as_array().into_iter().flatten().filter_map(Value::as_str) {
                    // An absent payload is intentional for locally prepared
                    // operations. Never import a file, device or credential.
                    self.desktop_alias(family, member, uid, listed_args(description, family, member));
                }
                continue;
            }
            for variant in std::iter::once(spec).chain(entries(spec, "oneOf")).chain(entries(spec, "anyOf")) {
                let props = &variant["properties"];
                if MEDIA.contains(&family) {
                    // Externally tagged serde enums use a string for a unit
                    // variant, or a one-key object for a payload.
                    for name in entries(variant, "enum").chain(variant.get("const")).filter_map(Value::as_str) {
                        let args = if family == "call-start" {
                            json!({"thread":null,"person":null,"intent":name,"inputs":{}})
                        } else {
                            json!(name)
                        };
                        self.desktop_alias(family, name, uid, args);
                    }
                    if let Some(fields) = props.as_object().filter(|fields| fields.len() == 1) {
                        for (name, payload) in fields {
                            self.desktop_alias(family, name, uid, json!({(name):skeleton(payload, &mut 128)}));
                        }
                    }
                    continue;
                }
                let tag = &props["op"];
                let Some(name) = tag["const"].as_str().or_else(|| tag["enum"][0].as_str()) else { continue };
                let args = if TAGGED.contains(&family) {
                    skeleton(&props["args"], &mut 128)
                } else {
                    let mut fields = skeleton(variant, &mut 128);
                    if let Some(object) = fields.as_object_mut() {
                        object.remove("op");
                    }
                    fields
                };
                self.desktop_alias(family, name, uid, args);
            }
        }
    }

    fn operations(&mut self, owner:&str, description:&Value, families:&[&str]) {
        for family in families {
            let spec = &description[*family];
            for variant in entries(spec, "oneOf").chain(entries(spec, "anyOf")) {
                let props = &variant["properties"];
                let tag = &props["op"];
                let Some(op) = tag["const"].as_str().or_else(||tag["enum"][0].as_str()) else {continue};
                let mut remaining = 128;
                self.push("", Call {
                    owner: owner.to_owned(), member: format!("{family}/{op}"),
                    version: 1, subject: String::new(), part: Vec::new(),
                    args: skeleton(&props["args"], &mut remaining),
                });
            }
        }
    }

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
            if let Some(mut candidate) = Self::address(owner, version, entry)
                && !entries(reply, "interactive").any(|v| v == candidate.member.as_str())
            {
                if owner=="laboratory" && candidate.args.is_null()
                    && matches!(candidate.member.as_str(),"form"|"ports")
                {
                    candidate.args = reply["logic"][candidate.member.as_str()]["example"].clone();
                }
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
            "native" if matches!(request, Request::Discover { .. }) && reply["owner"] == "native" => {
                // The inventory is an index, not a source of granted arguments.
                // Emit unbound addresses only. The live owner checks the call.
                for row in entries(reply, "entries") {
                    if row["owner"] != "desktop" || row["version"] != 1 || row["manual"] == true
                        || row["registration"] == true { continue; }
                    if let (Some(family),Some(name)) = (row["family"].as_str(),row["declaration"].as_str())
                        && [NAMED,TAGGED,MEDIA,LISTED].iter().any(|families| families.contains(&family))
                    {
                        menu.desktop_alias(family, name, "", Value::Null);
                    }
                }
            }
            "desktop" => menu.desktop(reply),
            "design" => {
                menu.operations(owner, reply, &["desk", "imported"]);
                for member in entries(&reply["simulation"], "reads")
                    .chain(entries(&reply["simulation"], "actions"))
                    .filter_map(Value::as_str).filter(|m|m.starts_with("simulation/"))
                {
                    let args = reply["simulation"]["arguments"][member].clone();
                    menu.push("Private simulation", call(member,"",args));
                }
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
        let select = |args| Call { args, ..call("select", "") };
        if entries(v, "selection").any(|name| name == "select") {
            self.push("Clear selection", select(json!([])));
        }
        for entry in entries(v, "items") {
            if let Ok(create) = serde_json::from_value::<Call>(entry["create"].clone())
                && create.owner == "desktop"
            {
                self.push(entry["name"].as_str().unwrap_or_default(), create);
            }
            if let Some(id) = entry["uid"].as_str() {
                let name = entry["title"].as_str().unwrap_or(id);
                self.push(name, call("item", id));
                self.push(name, select(json!([id])));
            }
        }
        for window in entries(v, "windows") {
            if let Some(id) = window["uid"].as_str() {
                self.push(window["title"].as_str().unwrap_or(id), call("window", id));
            }
        }
        for command in entries(v, "commands") {
            if let Some(member) = command["member"].as_str() {
                self.push(command["name"].as_str().unwrap_or(member),
                    call(member, command["subject"].as_str().unwrap_or_default()));
            }
        }
        self.desktop_templates(v, "");
        // The tagged enums are the native Workspace command definitions.
        // A partial template is intentionally visible for parameter editing.
        self.operations("desktop", v, &["workspace","presentation","component","document",
            "organ","castle","placement","mesh","transfer-simulation"]);
        if entries(v,"reads").any(|r|r=="display") {
            self.push("Current displays and preview",call("display",""));
            for (member,args) in [
                ("display/identify", Value::Null),
                ("display/test", json!({"heads":[{"name":""}]})),
                ("display/preview", json!({"heads":[{"name":""}]})),
                ("display/keep", json!({"preview":""})),
                ("display/revert", json!({"preview":""})),
            ] {
                self.push("",Call {args,..call(member,"")});
            }
        }
        let Some(uid) = v["uid"].as_str() else { return };
        if uid.starts_with("window/") {
            self.push(v["title"].as_str().unwrap_or(uid), call("window", uid));
            return;
        }
        let label = v["title"].as_str().unwrap_or(uid);
        self.push(label, select(json!([uid])));
        if v["simulation"].is_object() {
            for op in entries(&v["simulation"], "operations").filter_map(Value::as_str) {
                self.desktop_alias("simulation-native", op, uid, Value::Null);
            }
        }
        // These require a live owner on this exact placement. A generic
        // item kind or a template from another subject is insufficient.
        // Explorer roots are addressed by the placement and a stable opaque
        // part. A template never carries the granted path or backend token.
        for root in entries(v, "file_roots").take(16) {
            let Some(key) = root["part"][0].as_str().filter(|s| !s.is_empty()) else { continue };
            let name = root["name"].as_str().unwrap_or(label);
            for (member, args) in [
                ("files/new-file", json!({"dir":"","name":""})),
                ("files/new-folder", json!({"dir":"","name":""})),
                ("files/move", json!({"entry":"","to":""})),
                ("files/trash", json!({"entry":""})),
                ("files/restore", json!({"original":"","stored":""})),
            ] {
                self.push(name, Call { part:vec![key.into()], args, ..call(member,uid) });
            }
        }
        if v["media"] == true {
            self.push(label, call("media", uid));
            self.push(label, Call { args: json!({}), ..call("media/start", uid) });
            for member in ["media/stop", "media/hide", "media/show"] {
                self.push(label, call(member, uid));
            }
            self.push("Square pulse", Call { part: vec!["media".into()], ..call("event", uid) });
        }
        if v["area"] == true {
            self.push("Area entry and exit", Call {
                part: vec!["member-uid".into()], ..call("area-event", uid)
            });
        }
        if v["bench"] == true {
            let rail = json!({"selection":"Carriage","axis":0});
            let group = json!({"selection":"*","group":{
                "id":"room","mode":"live","by":"occurrence","capacity":128,
                "listed":"all","excluded":"none","remember_ms":0,"definitions":{}
            }});
            for (member, args) in [
                ("bench", json!({"catalog":{"offset":0,"limit":64}})),
                ("bench/position", rail),
                ("bench/target", json!({"selection":"Carriage","axis":0,"position_m":0.2,"duration_ns":2000000000_u64})),
                ("bench/group", group),
                ("bench/preview", json!({"selection":"*"})),
                ("bench/motion", json!({"selection":"*","simulate":true,"settings":{"program":{"cues":[{
                    "id":1,"selection":0,"at_ns":0,"operation":{"move_object":{
                        "space":"world","coordinates_m":[0.1,0,0],"relative":true,"axis":[0,0,1],
                        "angle_rad":0.5,"duration_ns":500000000,"release":"rest","interpolation":"linear"
                    }}
                }]}}})),
                ("bench/keep", json!({"candidate":""})),
                ("bench/release", json!({"candidate":""})),
                ("bench/undo", Value::Null),
            ] {
                self.push(label, Call { args, ..call(member, uid) });
            }
        }
        for c in entries(v, "controls") {
            let name = c["name"]
                .as_str()
                .or(c["role"].as_str())
                .unwrap_or("Control");
            let Ok(path) = serde_json::from_value::<Vec<String>>(c["part"].clone()) else {
                continue;
            };
            if c["available"] == true && entries(c,"events").any(Value::is_string) && !path.is_empty() {
                self.push(name, Call { part:path.clone(), ..call("event", uid) });
            }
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
    fn desktop_catalogue_preserves_history_and_projects_declared_aliases() {
        let describe = Request::Describe { owner: Some("desktop".into()), member: None };
        let menu = Catalogue::from_reply(&describe, &json!({
            "commands":[{"member":"command/edit.undo","subject":"global-scene-history"},
                        {"member":"command/plain","subject":""}],
            "controller":{"oneOf":[{"type":"object","properties":{"op":{"const":"run"},
                "args":{"type":"object","required":["count"],"properties":{"count":{"type":"integer"}}}}}]},
            "desktop-opening":{"oneOf":[{"type":"object","required":["op","uid"],
                "properties":{"op":{"const":"open-record"},"uid":{"type":"string"}}}]},
            "video":{"oneOf":[{"enum":["Position"]},{"properties":{"Pause":{"type":"boolean"}}}]},
            "fiote-voice":["Check"], "simulation-native":["Run"]
        }));
        let get = |member: &str| menu.choices.iter()
            .find(|(_, row)| row["member"] == member).unwrap().1.clone();
        assert_eq!(get("command/edit.undo")["subject"], "global-scene-history");
        assert_eq!(get("command/plain")["subject"], "");
        assert_eq!(get("controller/run")["args"], json!({"count":null}));
        assert_eq!(get("desktop-opening/open-record")["args"], json!({"uid":""}));
        assert_eq!(get("video/Position")["args"], "Position");
        assert_eq!(get("video/Pause")["args"], json!({"Pause":null}));
        assert_eq!(get("fiote-voice/Check")["args"], Value::Null);
        assert_eq!(get("simulation-native/Run")["subject"], "");
        let mounted = Catalogue::from_reply(&Request::Discover {
            owner:"desktop".into(), query:json!({"subject":"a"})
        }, &json!({"uid":"a","simulation":{"operations":["Run"],"draft":"private"}}));
        assert_eq!(mounted.choices.iter().find(|(_,v)| v["member"]=="simulation-native/Run").unwrap().1,
            json!({"owner":"desktop","member":"simulation-native/Run","subject":"a",
                   "version":1,"part":[],"args":null}));
    }

    #[test]
    fn native_desktop_entries_offer_calls_without_private_payloads() {
        let discover = Request::Discover { owner:"native".into(), query:json!({"limit":16}) };
        let reply = json!({"version":1,"owner":"native","entries":[
            {"version":1,"owner":"desktop","family":"sync-request","declaration":"Access",
             "subject":"private","args":{"password":"secret"},"fields":{"token":"private"}},
            {"version":1,"owner":"desktop","family":"media-patches","declaration":"amber"},
            {"version":1,"owner":"desktop","family":"fiote-voice","declaration":"Read","manual":true},
            {"version":1,"owner":"engine","family":"topology","declaration":"room"},
            {"version":2,"owner":"desktop","family":"controller","declaration":"later"},
            {"version":1,"owner":"desktop","family":"controller","declaration":"bad/address"}
        ],"next_query":{"offset":6,"limit":16}});
        let menu = Catalogue::from_reply(&discover, &reply);
        assert_eq!(menu.choices.len(), 1);
        assert_eq!(menu.choices[0].1, json!({"owner":"desktop","member":"sync-request/Access",
            "version":1,"subject":"","part":[],"args":null}));
        assert!(matches!(menu.next,Some(Request::Discover{query,..}) if query["offset"] == 6));
        assert!(Catalogue::from_reply(&Request::List, &reply).choices.is_empty());
    }

    #[test]
    fn desktop_templates_follow_live_placement_capabilities() {
        let req = Request::Discover { owner: "desktop".into(), query: json!({"subject":"local"}) };
        let square = Catalogue::from_reply(&req, &json!({"uid":"local","media":true}));
        let choice = |m: &str| square.choices.iter().find(|(_,v)| v["member"]==m).unwrap().1.clone();
        assert_eq!(choice("select")["args"], json!(["local"]));
        assert_eq!(choice("media/start")["args"], json!({}));
        assert_eq!(choice("event")["part"], json!(["media"]));
        assert!(!square.choices.iter().any(|(_,v)| v["member"]=="bench"));
        let bench = Catalogue::from_reply(&req, &json!({"uid":"local","bench":true}));
        for member in ["bench/position","bench/motion","bench/target","bench/keep","bench/undo"] {
            assert_eq!(bench.choices.iter().filter(|(_,v)| v["member"]==member && v["subject"]=="local").count(), 1);
        }
        assert!(!bench.choices.iter().any(|(_,v)| v["member"]=="event"));
        let unmounted = Catalogue::from_reply(&req, &json!({"uid":"local","kind":"Square"}));
        assert_eq!(unmounted.choices.len(), 1);
        let controls = Catalogue::from_reply(&req, &json!({"uid":"local","controls":[
            {"available":true,"name":"Lift","part":["key/lift"],"events":["pressed","released"]},
            {"available":false,"name":"Drop","part":["key/drop"],"events":["activated"]}
        ]}));
        let events = controls.choices.iter().filter(|(_,v)|v["member"]=="event").collect::<Vec<_>>();
        assert_eq!(events.len(),1);
        assert_eq!(events[0].1["part"],json!(["key/lift"]));
    }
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
