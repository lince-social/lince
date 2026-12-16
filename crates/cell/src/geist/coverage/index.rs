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
    /// Pin the static member as well as the enclosing inventory. A stale
    /// deep link must never silently resolve to a different declaration.
    key: Option<String>,
    deployment: Option<String>,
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
        "desktop" if family=="display" => (
            "currently connected outputs and preview deadline",
            "empty subject and part, display read or display/<op>",
            "reviewed temporary change followed by separate confirmation for persistence",
        ),
        "desktop" if family=="fiote-voice" => (
            "local Fiote placement with Assistant open",
            "placement UID, empty part and null arguments",
            "select a one-time voice permission and review within 60 seconds. Only the Assistant receives the private selection",
        ),
        "desktop" if matches!(family,"insight"|"insight-control"|"insight-panel"|"insight-update") => (
            "current local Information, Record or Sync state",
            "no subject or part, named fields only",
            "review the current state. Update operations additionally consume a protected one-use decision",
        ),
        "desktop" if matches!(family,"space-configuration"|"space-map"|"space-navigation"|"space-view"
            |"simulation-native"|"simulation-command") => (
            "active local panel, current Cell and selected placement",
            "placement UID with no part",
            "review each native request. Queue acceptance does not establish completion",
        ),
        "desktop" if matches!(family,"desktop-preferences"|"desktop-opening"|"desktop-mode"|"desktop-session") => (
            "local desktop, operator approval and current settings",
            "empty subject and part, named fields, outer op fixed by the member",
            "recheck settings and session on commit. A queued change still needs the editor to process it",
        ),
        "desktop" if family=="files" => (
            "File Explorer placement and root hash",
            "files/<op> within the current writable grant",
            "reviewed change with owner receipt and recovery ticket for trash",
        ),
        "desktop" if sync_panel::families().contains(&family) => (
            "mounted Sync placement, current panel and Cell",
            "desktop <family>/<Command> on the placement UID with empty part",
            "reviewed queue admission. Release terminates the matching subscription",
        ),
        "desktop" if matches!(family, "media-request" | "speech" | "video" | "call" | "call-start") => (
            "mounted media placement, its current session and native settings",
            "desktop <family>/<op> on the placement UID with empty part",
            "reviewed request queued by the owner. Physical effects require separate evidence",
        ),
        "desktop" if matches!(family, "studio" | "controller" | "controller-file" | "controller-service") => (
            "mounted Laboratory placement, live Geist studio and focused controller",
            "desktop <family>/<op> on the placement UID with empty part",
            "owner edit, reviewed file transfer or service invocation",
        ),
        "desktop" => (
            "attached window, placement, component or control",
            "placement UID, part and semantic control key or live incarnation",
            "native owner transaction or scoped hold",
        ),
        "services" => (
            "principal and service stream",
            "transport message, events cursor or operator notifications read",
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
        "ecad-prototype" => "study.input.json.command",
        "ecad-fork" => "study.input.json.edit",
        "experiments" => "study.input.json.study",
        "laboratory-members" => "laboratory call.member",
        "form-ops" | "form-effects" | "form-triggers" | "port-causality" =>
            "laboratory form, bounded Program and declared ports",
        "port-conversions" => "laboratory ports, checked Link",
        "simulation" | "simulation-reads" => "design simulation/<op> on a named private session",
        "simulation-edits" => "design simulation/edit/<op> on a staged proposal",
        "organ" | "castle" | "placement" | "mesh" | "transfer-simulation" | "files" | "display" =>
            "desktop <family>/<op> with the approved native address",
        "desktop-preferences" | "desktop-opening" | "desktop-mode" | "desktop-session" =>
            "desktop <family>/<op>, empty subject and part, args without an outer op",
        "topology" =>
            "desktop topology/<op> on the saved placement. Undo instead requires global-scene-history and args.editor",
        "board-arrangement" =>
            "desktop <family>/<op> on the current saved placement UID with empty part",
        "area-drawing" =>
            "desktop area-drawing/<op> in the active workspace with logical pixel offsets from the view centre",
        "fiote-voice"=>"desktop fiote-voice/<Operation> on the local Fiote UID with empty part and null arguments",
        "insight"|"insight-control"|"insight-panel"|"insight-update"=>
            "desktop <family>/<op>, empty subject and part. The outer operation is fixed by the member",
        "space-configuration"|"space-map"|"space-navigation"|"space-view"=>
            "desktop <family>/<Op>, mounted placement UID, no part, named public fields or null after direct preparation",
        "simulation-native"|"simulation-command"=>
            "desktop <family>/<Op> on the Simulation Castle, no part, command in args",
        id if sync_panel::families().contains(&id) =>
            "Sync panel args for a public command, null after private preparation on that panel",
        "media-request" | "speech" | "video" | "call" =>
            "desktop <family>/<op> with the matching externally tagged operation in args",
        "call-start" =>
            "desktop call-start/<op> with selected thread, Person, matching intent and explicit inputs",
        "studio" | "controller" | "controller-file" | "controller-service" =>
            "desktop <family>/<op> with Laboratory placement UID and empty part",
        "imported" => "design imported/<op> on a private document branch, with a copy UID and optional element path",
        "desk" => "design desk/<op> on the live desk grant UID and an offered local target",
        "motions" => "bench/motion args.settings.program.cues[].operation",
        "media" => "desktop call.member on the selected Square",
        "media-events" => "desktop event on the Square, part [media], args null",
        "media-adapters" => "media/start args.processor",
        "media-instructions" => "media/start args.instruction",
        "media-patches" => "media/start args.patch",
        "media-progress" => "processor response status",
        "owner-modes" => "register-owner declaration.members[].kind",
        "selection" => "desktop select args[]",
        "desktop-reads" => "draft.reads[].member",
        "desktop-events" => "draft.runtime.graph.trigger.event",
        "area-events" => "area-event on a placement with part [member UID], args null",
        "graph-sources" => "draft.runtime.graph.nodes[].inputs[].source",
        "state-boundaries" => "draft.runtime.graph.state[].boundary",
        "graph-channels" => "draft.runtime.graph.channels",
        "group-selectors" => "bench/group args.group.listed and args.group.excluded",
        "processors" => "draft.runtime.graph.nodes[].processor",
        "conversions" => "draft.runtime.graph.nodes[].processor.conversion",
        "lifetimes" => "draft.runtime.graph.groups[].lifetime",
        "delivery" => "draft.runtime.graph.nodes[].inputs[].field.delivery",
        "overflow" => "draft.runtime.graph.nodes[].inputs[].queue",
        "media-formats" | "media-samples" | "media-pixels" => "media field domain",
        "karma-inputs" => "Karma Geist consequence inputs",
        "karma-actions" => "Karma Geist consequence operation",
        "site" => "site preview input.steps[].operation or continue operations[]",
        "site-edits" => "site",
        "jobs" => "train.operation",
        "methods" => "train.operation.Create.method",
        "model" => "model.task",
        "studies" => "study.method",
        "expressions" | "domains" | "runtimes" => "behavior draft",
        "triggers" | "inputs" | "karma" => "Karma Program",
        "orders" | "predicates" => "Protein query",
        "aggregates" => "Protein query aggregate.op",
        "grouping" => "Protein query aggregate.by",
        "link-endpoints" => "Protein query order[].link.higher",
        "link-directions" => "Protein query where[].relation.direction",
        "date-fields" => "Protein query where[].work_date.field",
        "date-comparisons" => "Protein query where[].work_date.op",
        "services.command" => "services command args.request.operation, with matching Command and run identifiers",
        "services.fiote" | "services.speech" | "services.voice" =>
            "Set the external variant at the parent request path. Unit variants are strings. Use the direct session for secrets, recorded audio or operator answers.",
        "services.connections" => "services fiote args.request.Connections.request.operation, using record on Connections. Never supply an API key through a binding.",
        "engine.command-configuration" => "engine save-karma-command args.configuration.kind",
        "engine.workspace-record-edit" => "workspace preview change.edit_record edits[].operation. The host rechecks before any separate proposal.",
        "engine.trust-claims" | "engine.trust-recipes" | "engine.trust-custody" |
        "engine.trust-serving" | "engine.trust-remote" | "engine.receipt-delivery" =>
            "engine action args. Apply the parent selectors, then set kind at the selected request path.",
        "replies" => "events or direct operator notifications read",
        _ => family,
    };
    let parent = &inventory()[family]["parent"];
    Ok(
        json!({"subject":subject,"address":address,"container":container,"parent":parent,
        "persistence":change,"owner_contract":{"do":"describe","owner":owner},
        "authority":"Resolve the concrete subject with offer before delegating. Check applies again at dispatch.",
        "constraints":"Use the live schema and offer for frame, range, units, physical fidelity and review.",
        "history":["history","replay","reconcile"],"execution":"unmeasured"}),
    )
}

/// Source fields are declarations, not active grants. A unit inferred
/// from a concrete live target is deliberately absent from this static index.
fn contract(family: &str, member: &str, args: &Value) -> Value {
    let (direction, delivery, authority, reference) = match family {
        "desktop-events" => ("output", "event", "native input and mounted incarnation", "owner gesture"),
        "area-events" => ("output", "event", "current area and member incarnations", "committed crossing"),
        "media-events" => ("output", "event", "source grant and score disclosure", "Square pulse"),
        "desktop-reads" if member=="display" => ("output", "value", "empty subject and part on attached desktop", "connected outputs and active trial"),
        "desktop-reads" => ("output", "value", "visible local subject", "native inspector"),
        "media" => ("input", "event", "local Square and source grant", "media controls"),
        "organ" | "castle" => ("input", "event", "local library and selection", "native library"),
        "files" => ("input", "event", "local operator and writable grant", "file manager"),
        id if sync_panel::families().contains(&id) =>
            ("input", "event", "matching Sync panel, source and local review", "Sync request"),
        "video" => ("input", "event", "local review and active video", "playback"),
        "speech" if member=="Inspect" => ("input", "event", "local review and mounted speech panel", "speech inspection"),
        "media-request" if member=="Library" => ("input", "event", "local review and mounted library", "library"),
        "media-request" | "speech" | "call" | "call-start" =>
            ("input", "event", "Park, local review and one-use permission for the exact ticket", "media session"),
        "studio" | "controller" => ("input", "event", "current local studio, focus and review", "Geist editor"),
        "controller-file" => ("input", "event", "reviewed file and mounted controller", "controller files"),
        "controller-service" => ("input", "event", "reviewed provider and mounted controller", "controller service"),
        "display" if member=="identify" => ("input", "event", "attached desktop", "monitor labels"),
        "display" if member=="preview" => ("input", "event", "reviewed Park trial", "temporary arrangement"),
        "display" if member=="keep" => ("input", "event", "reviewed Park confirmation before deadline", "current trial"),
        "display" if member=="revert" => ("input", "event", "current Park trial before deadline", "restore displays"),
        "display" => ("input", "event", "Park output configuration", "test arrangement"),
        "topology" if member=="read"=>("output","value","current topology placement","saved scene"),
        "topology" if member=="undo"=>("input","event","review of global-scene-history and exact editor","whole scene undo or redo"),
        "board-arrangement" | "topology"=>("input","event","local review on saved placement","scene edit"),
        "area-drawing"=>("input","event","local review in the active workspace","complete drawing"),
        "fiote-voice"=>("input","event","one protected Assistant selection plus review","native voice queue"),
        "insight-panel" if matches!(member,"park-waits"|"checks-disabled")=>
            ("output","value","current Information service","status line visibility"),
        "insight-control"=>("input","event","local review of the exact declared change","Record control"),
        "insight" if member=="record-control"=>
            ("input","event","local review of the exact declared change","Record control"),
        "insight" if member.starts_with("sync-")=>
            ("input","event","local review of the current history","sync diagnostics"),
        "insight"|"insight-panel"|"insight-update"=>
            ("input","event","direct one-use permission and local review","update service"),
        "space-configuration"|"space-map"|"space-navigation"|"space-view"=>
            ("input","event","review on the mounted local panel","Space command"),
        "simulation-native"|"simulation-command"=>
            ("input","event","review on the mounted Simulation Castle","queued simulation"),
        "desktop-preferences" if matches!(member,"program"|"external") =>
            ("input","event","local review and privately prepared program draft","program preference"),
        "desktop-preferences" if matches!(member,"tablet"|"forget-tablet"|"display") =>
            ("input","event","Park device and local review","device preference"),
        "desktop-preferences" if member=="mode" =>
            ("input","event","Park display, review required for trial and change","display mode"),
        "desktop-preferences" if member=="arrangement" =>
            ("input","event","local Identify, Park tests and changes, reviewed preview and keep","display arrangement"),
        "desktop-preferences" => ("input","event","local review","desktop setting"),
        "desktop-opening" if matches!(member,"probe"|"reapply") =>
            ("input","event","reviewed Park window selection","opening rules"),
        "desktop-opening" => ("input","event","local review","opening rules"),
        "desktop-mode" if member=="list" => ("input","event","Park display","available modes"),
        "desktop-mode" => ("input","event","reviewed Park mode and current trial","display mode"),
        "desktop-session" => ("input","event","reviewed Park session","revoke session authority"),
        "placement" | "mesh" => ("input", "event", "current placement", "native placement editor"),
        "transfer-simulation" => ("input", "event", "authorized Transfer projection", "native simulation"),
        "imported" => ("input", "event", "private branch and selected occurrence", "document edit"),
        "desk" => ("input", "event", "local delegated room and remaining edit allowance", "desk operation"),
        "design" if member == "desk" => ("output", "value", "live desk grant", "current delegation"),
        "design" if member == "imported" => ("output", "value", "private document and pinned asset", "copy elements"),
        "simulation" | "simulation-edits" | "simulation-reads" => {
            if family=="simulation-reads" || matches!(member,"quantity"|"status") {
                ("input","value","local operator and record:read","private simulation reading")
            } else {
                ("input","event","local operator, record:update and review","private simulation")
            }
        }
        "form-ops" | "form-effects" | "form-triggers" | "port-conversions" | "port-causality" =>
            ("input","value","record:read and a checked form or Link","private kernel evaluation"),
        "group-selectors" => ("input", "value", "permitted occurrences and current Record query", "bench group inspector"),
        "state-boundaries" | "graph-channels" => ("contract", "declared", "pinned activation", "graph plan"),
        "motions" => ("input", "event", "motion selection and limits", "private bench preview"),
        "processors" | "conversions" => ("transform", "declared", "typed inputs and disclosure", "binding preview"),
        "graph-sources" | "karma-inputs" => ("input", "declared", "declared read paths", "resolved observations"),
        "media-progress" => ("output", "event", "output and capture grants", "media timeline"),
        "media-formats" | "media-pixels" | "media-samples" | "delivery" | "overflow" =>
            ("contract", "declared", "producer and reader grants", "delivery contract"),
        "protein" | "orders" | "predicates" | "aggregates" | "grouping" | "link-endpoints"
        | "link-directions" | "date-fields" | "date-comparisons" =>
            ("input", "value", "permitted projection", "native read"),
        "replies" if member=="notifications" => ("output", "value", "local operator, empty subject and part", "pending notifications"),
        "replies" => ("output", "event", "private service session", "service events"),
        "services.command" => ("input", "event", "local operator, session and review", "Command terminal"),
        "services.fiote" | "services.connections" | "services.speech" | "services.voice" =>
            ("input", "event", "local operator, session and review", "local assistant or speech service"),
        "engine.workspace-record-edit" => ("input", "value", "workspace preview authority and Record grants", "isolated host preview"),
        "services" => ("input", "event", "service session and review", "service message"),
        "karma" => ("transform", "occurrence", "approved Program and typed inputs", "frozen evaluator"),
        "inputs" => ("input", "value", "declared Program read and current grant", "frozen Program input"),
        "triggers" => ("input", "event", "declared Program channel", "frozen trigger"),
        "controls" | "selection" => ("input", "event", "active modal and manual input priority", "native interaction"),
        "shortcuts" => ("input", "event", "command scope and current selection", "key bindings"),
        "engineering" | "engineering-edits" | "ecad-prototype" | "ecad-fork" | "experiments" =>
            ("input", "value", "private simulation", "Laboratory study"),
        _ => ("input", "value", "concrete owner offer", "native operation"),
    };
    let mut fields = Fields::new();
    let public;
    let args=if sync_panel::families().contains(&family) {
        public=sync_panel::arguments(family,member,args);
        &public
    } else { args };
    if let Some(map) = args.as_object() {
        for (name, ty) in map {
            if matches!(name.as_str(), "native" | "slot" | "resolved") && map.contains_key("native") {
                continue;
            }
            let unit = match name.as_str() {
                "at" | "to" if family=="desk" => Some("m"),
                "0" if family=="video" && member=="Seek" => Some("ms"),
                "0" if family=="mesh" && member=="uniform-scale-permille" => Some("permille"),
                "0" if family=="mesh" && member=="colour" => Some("RGB"),
                "0" if family=="placement" && matches!(member,"depth"|"depth-step"|"move") => Some("scene units"),
                "1" if family=="placement" && member=="rotate" => Some("rad"),
                "local" if family=="placement" && member=="room-local" => Some("scene units"),
                "turn" if family=="placement" && member=="room-local" => Some("deg"),
                "coordinates_m" | "offset_m" | "center_m" | "height_m" | "position_m" => Some("m"),
                "angle_rad" => Some("rad"),
                "impulse_ns" => Some("N·s"),
                "duration_ns" | "interval_ns" | "end_ns" | "until_ns" | "delay_ns" => Some("ns"),
                "duration_ms" | "max_age_ms" => Some("ms"),
                "mass_kg" => Some("kg"),
                _ => None,
            };
            let projection = match ty.as_str() {
                Some("f64" | "f32" | "i8" | "i16" | "i32" | "u8" | "u16" | "u32") => "number",
                Some("bool") => "flag",
                Some("u64" | "i64") => "checked decimal",
                _ => "typed argument",
            };
            let annotations = &inventory()[family]["metadata"][member]["fields"][name];
            let bounds = match (family, name.as_str()) {
                ("video","0") if member=="Seek" => json!({"min":0,"max":i64::MAX as u64 / 1_000_000}),
                ("services.command","cols") => json!({"min":10,"max":240}),
                ("services.command","rows") => json!({"min":4,"max":100}),
                ("services.command","script") => json!({"min_bytes":1,"max_bytes":65_536}),
                ("media","max_age_ms") => json!({"min":1,"max":500}),
                ("media","frames") => json!({"min":1,"max":36000}),
                ("media","size") => json!({"min":[8,8],"max":[1920,1080]}),
                ("media-events","score") => json!({"min":0.9,"max":1.0}),
                ("laboratory-members","until_ns"|"delay_ns") if matches!(member,"form"|"ports") =>
                    json!({"min":0,"max":3_600_000_000_000u64}),
                ("laboratory-members","nodes") if member=="form" => json!({"items":512}),
                ("laboratory-members","timers") if member=="form" => json!({"min":0,"max":32}),
                ("laboratory-members","state"|"ports"|"reactions") if member=="form" => json!({"items":64}),
                ("laboratory-members","samples") if member=="form" => json!({"items":256}),
                ("mesh","0") if member=="colour" => json!({"min":0,"max":0xff_ffff}),
                ("placement","0") if member=="depth" => json!({"min":1,"max":100_000}),
                ("placement","0") if member=="rotate" => json!({"min":0,"max":2}),
                ("organ"|"castle", "items") => json!({"items":256}),
                ("controls", "fraction") => json!({"min":0,"max":1}),
                ("controls", "clicks") => json!({"min":1,"max":3}),
                ("controls", "point" | "travel" | "steps") => json!({"min":-1_000_000,"max":1_000_000}),
                ("controls", "text" | "bytes") => json!({"max_bytes":1<<20}),
                _ => Value::Null,
            };
            let conversions = match projection {
                "number" => &["identity", "real"][..],
                "flag" => &["identity", "flag"][..],
                "checked decimal" => &["identity", "explicit precision conversion required"][..],
                _ => &["identity"][..],
            };
            let field_direction = if family == "desktop-reads" && member=="bench/position" { "input" } else {direction};
            let frame = match family {
                "motions" => Some("world or parent"),
                "desk" if matches!(name.as_str(),"at"|"to") => Some("delegated room"),
                "imported" if name=="pose" => Some("imported copy"),
                "placement" if member=="room-local" => Some("room home"),
                "placement" if matches!(member,"move"|"rotate") => Some("native scene"),
                _ => None,
            };
            fields.insert(name.clone(), json!({"direction":field_direction,"delivery":delivery,
                "allowed_delivery":[delivery], "conversion_candidates":conversions,
                "authority":authority, "destinations":{"tested":[],"requires":"typed owner offer"},
                "annotations":annotations,"range":bounds,"frame":frame,
                "projection":projection,"unit":unit,"native":ty}));
        }
    }
    let semantics = match (family, member) {
        ("topology","read")=>
            "Use next_offset to page each category in groups of 64. Restart if the workspace or scene version changes.",
        ("topology","undo")=>
            "Undo affects the whole scene. Use subject global-scene-history, args.editor for the current topology editor UID and args.redo for direction. A placement grant alone cannot change history.",
        ("shortcuts","edit.undo"|"edit.redo")=>
            "Use subject global-scene-history with an empty part. This command affects the whole scene.",
        ("workspace","run-command")=>
            "Use subject global-scene-history for edit.undo and edit.redo. Other global commands require empty subject. Leave part empty for all commands.",
        ("fiote-voice","Listen")=>
            "Prepare the listening mode, microphone and current recipient on the Assistant page in Park. Listening may send speech to a provider at its rates. Releasing the binding stops its active listener.",
        ("fiote-voice","Import")=>
            "Choose a wake reference through the Assistant picker. File access stays in this local session.",
        ("fiote-voice","Read")=>
            "Allow the latest completed reply on the selected speaker in Park. A replacement reply cancels approval.",
        ("fiote-voice",_)=>
            "Use one Assistant permission and review with null arguments within 60 seconds. A queued operation can still fail. See the Assistant for results.",
        ("insight-panel","park-waits"|"checks-disabled")=>
            "Read this status line's visibility. It has no activation or update effect.",
        ("insight-control",_)|("insight","record-control")=>
            "Use the index in the current Record declaration. The owner resolves the exact allowed action again on apply.",
        ("insight","sync-clear")=>
            "Clear only the retained diagnostics reviewed. A later entry invalidates the review. Pending sync work is separate.",
        ("insight","sync-keep"|"sync-history")=>
            "Change retention for local sync diagnostics only. Preserve the entry limit and untouched policy fields.",
        ("insight",_)|("insight-panel",_)|("insight-update",_)=>
            "Allow once on the Information page and review within 60 seconds. Even Check can install when automatic updates are enabled. A request does not confirm an installation or restart.",
        ("space-configuration"|"space-map"|"space-navigation"|"space-view",_)
            if inventory()[family]["metadata"][member]["private_preparation"]==true=>
            "Prepare on the mounted panel and review within 60 seconds. Only null crosses this binding.",
        ("space-view","Feed"|"Paint")=>"Refresh the current mounted view with its current scope and camera.",
        ("simulation-native",_)=>"Use null for the matching current draft or job, or supply the matching Start or Control command.",
        ("simulation-command",_)=>"Supply the exact native command. Release cancels this binding's active job and observation.",
        ("desktop-preferences","program"|"external") =>
            "Only the prepared row ID crosses the binding. Confirm the exact saved draft locally.",
        ("desktop-preferences","arrangement") =>
            "The selected display operation supplies its own authority and outcome. Only Identify runs outside Park.",
        ("desktop-mode","keep"|"revert") =>
            "Supply the named output and its current display.mode_preview. The trial expires automatically.",
        (id, _) if sync_panel::families().contains(&id) && sync_panel::private(id,member) =>
            "Prepare the exact private operation on this panel and review within 60 seconds. Pass null only.",
        (id, _) if sync_panel::families().contains(&id) =>
            "Only public fields cross the binding. A stream replaces its previous subscription. Queue admission does not assert a remote effect.",
        ("bench", "bench/target") => "Attached SI drive only. Returns separate requested, applied and measured data.",
        ("desktop-reads", "bench/position") => "Committed metres along a named rail at a pinned document revision. Null on unavailability.",
        ("bench" | "desktop-reads", "bench/group") => "Complete authorized membership. Re-resolve every current grant before one atomic private action.",
        ("motions", "move_object") => "World or parent SI path, explicit duration and release. No saved placement edit.",
        ("motions", "target") => "Named drive limits and joint units. Unsupported without a feedback drive.",
        ("motions", "add_momentum") => "One world or parent impulse about the declared centre offset.",
        ("conversions", "crossing") => "Rising threshold with explicit rearm and pinned state.",
        ("media", _) => "Presentation release cancels this activation. Source and disclosure stay separate.",
        ("call-start", "Join") => "Join with empty inputs. Never start a camera or microphone implicitly.",
        ("media-request" | "speech" | "video" | "call" | "call-start", _) =>
            "A queue receipt proves admission only. Recheck the mounted session and review before delivery.",
        ("desk", _) => "Use only the operations currently returned by the live desk grant. Check selection, room and edit allowance again on commit. Replays preserve the authorized receipt.",
        ("imported", _) => "Edits affect the selected copy on the reviewed branch. The immutable source is pinned by digest and the branch supports undo.",
        ("form-ops" | "form-effects" | "form-triggers" | "port-conversions" | "port-causality", _)
        | ("laboratory-members", "form" | "ports") =>
            "Bounded local reading with explicit units and causality. Repeat with the same inputs. No durable change.",
        ("simulation" | "simulation-edits" | "simulation-reads", _) =>
            "Ticket replay and stale guards apply to the private session. Release discards the staged proposal.",
        _ => "Resolve units, bounds, conversions, identity and scope through the live owner offer.",
    };
    json!({"direction":direction,"delivery":delivery,"authority":authority,"reference":reference,
        "arguments":fields,"semantics":semantics,
        "destinations":{"model":"resolve","karma":"resolve","behavior":"resolve"},
        "verification":{"fixture":"unmeasured","target_scene":"unmeasured"}})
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
    if q.key.is_some() && (q.family.is_none() || q.member.is_none() || q.offset != 0) {
        return Err("Pin a single member and family with an operation key".into());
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
            if q.deployment.as_ref().is_some_and(|id| !super::route::deployments(owner, name, member)
                .iter().any(|(client,backend)| id == &format!("{client}/{backend}"))) {
                continue;
            }
            if q.member.as_ref().is_some_and(|v| v != member) {
                continue;
            }
            if offset < q.offset {
                offset += 1;
                continue;
            }
            if entries.len() >= limit {
                next = Some(json!({"owner":q.owner,"family":q.family,"member":q.member,
                    "deployment":q.deployment,"offset":offset,"limit":limit,"inventory":revision()}));
                break 'families;
            }
            if !routes.contains_key(name) {
                routes.insert(
                    name.clone(),
                    json!({"owner":owner,"source":family["declaration"],
                    "tag":family["tag"],"route":route(name,owner)?,"handlers":handlers()[owner]}),
                );
            }
            let mut entry = json!({"owner":owner,
                "family":name,"declaration":member,"fields":args,"version":1,
                "registration":family["registry"]==true,
                "contract":contract(name,member,args)});
            super::route::enrich(&mut entry, owner, name, member)?;
            if q.key.as_deref().is_some_and(|key| entry["key"] != key) {
                return Err("The pinned operation does not match its declaration".into());
            }
            entries.push(entry);
            offset += 1;
        }
    }
    if q.key.is_some() && entries.len() != 1 {
        return Err("Pinned operation is unavailable in this deployment".into());
    }
    Ok(
        json!({"version":1,"owner":"native","inventory":revision(),"entries":entries,"routes":routes,
        "lifecycle":handlers()["shared"],"case_sources":handlers()["cases"],"next_query":next,
        "resolve":"Request coverage to reconcile these declarations against the current deployments."}),
    )
}
