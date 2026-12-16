//! Readbacks and receipts are a separate contract. A successful submission
//! only proves the stage the owner has actually acknowledged.
use super::*;

type Output = (&'static str, &'static str, Option<&'static str>, &'static str);

fn layout(owner: &str, family: &str, member: &str) -> &'static [Output] {
    match (owner,family,member) {
        (_, "desktop-reads","bench/position") => &[
            ("/valid","flag",None,"produced"),
            ("/position_m","nullable number",Some("m"),"measured"),
            ("/drive","nullable reference",None,"produced"),
            ("/rail/limits_m","range",Some("m"),"produced"),
        ],
        (_, "bench","bench/target") => &[
            ("/outcome/tracking/requested_m","number",Some("m"),"produced"),
            ("/outcome/tracking/applied_effort_n","number",Some("N"),"applied"),
            ("/outcome/tracking/position_m","number",Some("m"),"measured"),
            ("/outcome/tracking/error_m","number",Some("m"),"measured"),
            ("/outcome/tracking/saturated_steps","integer",Some("step"),"measured"),
            ("/outcome/tracking/bounded_steps","integer",Some("step"),"measured"),
        ],
        (_, "desktop-reads","control") => &[
            ("/value","nullable text",None,"produced"),
            ("/available","flag",None,"produced"),
            ("/focused","flag",None,"produced"),
            ("/checked","nullable flag",None,"produced"),
            ("/selected","nullable flag",None,"produced"),
            ("/range","nullable range",None,"produced"),
        ],
        (_, "desktop-reads","item") => &[
            ("/uid","reference",None,"produced"),
            ("/title","text",None,"produced"),
            ("/size","vector",Some("logical px"),"produced"),
            ("/mounted","flag",None,"produced"),
            ("/focused","flag",None,"produced"),
            ("/media","flag",None,"produced"),
            ("/bench","flag",None,"produced"),
        ],
        (_, "desktop-reads","organ" | "castle") => &[
            ("/busy","flag",None,"produced"),
            ("/items","references",None,"produced"),
            ("/status","nullable text",None,"produced"),
        ],
        (_, "desktop-reads","placement") => &[
            ("/uid","reference",None,"produced"),
            ("/version","counter string",None,"produced"),
            ("/position","vector",Some("scene units"),"measured"),
            ("/rotation_xyzw","quaternion",None,"measured"),
            ("/depth","number",Some("scene units"),"measured"),
            ("/mesh/scale_permille","nullable integer",Some("permille"),"measured"),
            ("/mesh/colour","nullable integer",Some("RGB"),"produced"),
        ],
        (_, "placement"|"mesh",_) => &[
            ("/outcome/applied","flag",None,"applied"),
            ("/outcome/flushed","flag",None,"applied"),
            ("/outcome/operations","integer",Some("operation"),"applied"),
        ],
        (_, "design", "desk") => &[
            ("/uid","reference",None,"produced"),
            ("/edits_left","integer",Some("operation"),"produced"),
            ("/available","granted operations",None,"produced"),
            ("/targets/*/at_m","vector",Some("m"),"measured"),
            ("/room/min_m","nullable vector",Some("m"),"produced"),
            ("/room/max_m","nullable vector",Some("m"),"produced"),
        ],
        (_, "desk", _) => &[
            ("/outcome/applied","flag",None,"applied"),
            ("/outcome/replayed","flag",None,"produced"),
            ("/outcome/request","reference",None,"applied"),
            ("/outcome/changed","references",None,"applied"),
            ("/outcome/created","references",None,"applied"),
            ("/outcome/commit_us","integer",Some("us"),"measured"),
        ],
        (_, "design", "imported") => &[
            ("/new_copy_uid","nullable reference",None,"produced"),
            ("/pin","nullable digest",None,"produced"),
            ("/elements/*/part","copy path",None,"produced"),
            ("/elements/*/hidden","flag",None,"produced"),
            ("/elements/*/at_m","vector",Some("m"),"measured"),
            ("/elements/*/rotation_xyzw","quaternion",None,"measured"),
            ("/elements/*/scale","number",None,"measured"),
        ],
        (_, "simulation", "status") => &[
            ("/kind","text",None,"produced"),
            ("/step","nullable integer",Some("step"),"produced"),
            ("/paired","nullable flag",None,"produced"),
        ],
        (_, "simulation", "quantity") => &[
            ("/value","nullable decimal",None,"produced"),
            ("/step","integer",Some("step"),"produced"),
        ],
        (_, "simulation-reads", "simulation/proposal") => &[
            ("/current","private record",None,"produced"),
            ("/proposal","nullable staged proposal",None,"produced"),
            ("/step","integer",Some("step"),"produced"),
        ],
        (_, "simulation" | "simulation-edits", _) => &[
            ("/kind","text",None,"delivered"),
            ("/step","integer",Some("step"),"applied"),
            ("/replayed","flag",None,"produced"),
            ("/edit","nullable digest",None,"produced"),
        ],
        (_, "laboratory-members","form") => &[
            ("/outputs","typed port map",None,"delivered"),
            ("/state","typed slot map",None,"applied"),
            ("/at_ns","integer",Some("ns"),"measured"),
            ("/next_ns","nullable integer",Some("ns"),"produced"),
            ("/work","integer",Some("event"),"measured"),
        ],
        (_, "laboratory-members","ports") => &[
            ("/conversion","text",None,"produced"),
            ("/scale","nullable number",None,"produced"),
            ("/sample","converted value",None,"converted"),
            ("/delay_ns","integer",Some("ns"),"produced"),
        ],
        (_, "desktop-reads","event" | "area-event") => &[
            ("/events","event names",None,"produced"),
            ("/incarnation","instance guard",None,"produced"),
        ],
        (_, "desktop-events","value") => &[
            ("/x","number",None,"produced"),
            ("/y","number",None,"produced"),
            ("/phase","text",None,"produced"),
        ],
        (_, "area-events",_) => &[
            ("/member","reference",None,"produced"),
            ("/generation","counter string",None,"produced"),
            ("/tick","counter string",Some("tick"),"produced"),
            ("/inside","flag",None,"produced"),
        ],
        (_, "desktop-reads","media") => &[
            ("/revision","counter string",None,"produced"),
            ("/session/state","text",None,"produced"),
            ("/session/score","nullable number",None,"produced"),
            ("/session/processed","nullable integer",Some("frame"),"produced"),
            ("/session/latched","nullable integer",Some("frame"),"delivered"),
            ("/session/host_presentations","counter string",Some("frame"),"displayed on host"),
            ("/session/p95_capture_to_host_presentation_ns","nullable counter string",Some("ns"),"measured on host"),
            ("/session/p95_capture_to_completion_ns","nullable counter string",Some("ns"),"measured"),
            ("/session/gaps","counter string",Some("frame"),"measured"),
        ],
        (_, "media",_) => &[
            ("/outcome/revision","counter string",None,"applied"),
            ("/outcome/incarnation","reference",None,"applied"),
        ],
        (_, "organ" | "castle" | "transfer-simulation" | "selection",_) => &[
            ("/outcome/queued","flag",None,"delivered"),
        ],
        (_, name, _) if sync_panel::families().contains(&name) => &[
            ("/outcome/queued","flag",None,"delivered"),
            ("/outcome/revision","count",None,"accepted"),
            ("/outcome/member","reference",None,"accepted"),
            ("/outcome/stream","flag",None,"accepted"),
        ],
        (_, "media-request" | "speech" | "call" | "call-start",_) => &[
            ("/outcome/queued","flag",None,"delivered"),
            ("/outcome/revision","count",None,"accepted"),
            ("/outcome/member","reference",None,"accepted"),
        ],
        (_, "video",_) => &[
            ("/outcome/queued","flag",None,"delivered"),
            ("/outcome/revision","count",None,"accepted"),
            ("/outcome/member","reference",None,"accepted"),
            ("/outcome/position_ms","integer",Some("ms"),"owner settings"),
            ("/outcome/paused","flag",None,"owner settings"),
            ("/outcome/muted","flag",None,"owner settings"),
        ],
        (_, "studio" | "controller" | "controller-file" | "controller-service",_) => &[
            ("/outcome/queued","flag",None,"delivered"),
            ("/outcome/generation","count",None,"accepted"),
            ("/outcome/member","reference",None,"accepted"),
        ],
        (_, "desktop-reads", "display") => &[
            ("/heads","connected displays",None,"produced"),
            ("/preview","nullable reference",None,"produced"),
        ],
        (_, "display", "identify") => &[("/outcome/labels_requested","count",None,"requested")],
        (_, "display", "test") => &[
            ("/outcome/tested","flag",None,"checked"),
            ("/outcome/changes","count",None,"checked"),
            ("/outcome/applied","flag",None,"checked"),
        ],
        (_, "display", "preview") => &[
            ("/outcome/changes","count",None,"applied"),
            ("/outcome/preview","reference",None,"applied"),
            ("/outcome/trial_ns","integer",Some("ns"),"applied"),
        ],
        (_, "display", "keep") => &[
            ("/outcome/kept","flag",None,"applied"),
            ("/outcome/preferences","text",None,"requested"),
        ],
        (_, "display", "revert") => &[("/outcome/reverted","flag",None,"applied")],
        (_, "files", "new-file" | "new-folder") => &[
            ("/outcome/created","relative path",None,"applied"),
        ],
        (_, "files", "move") => &[
            ("/outcome/from","relative path",None,"applied"),
            ("/outcome/to","relative path",None,"applied"),
        ],
        (_, "files", "trash") => &[
            ("/outcome/restore/original","relative path",None,"applied"),
            ("/outcome/restore/stored","grant-local restore name",None,"applied"),
        ],
        (_, "files", "restore") => &[
            ("/outcome/restored","relative path",None,"applied"),
        ],
        ("engine","engine",_) => &[
            ("/created","nullable reference",None,"produced"),
            ("/data","operation-specific value",None,"produced"),
            ("/facts","references",None,"produced"),
            ("/warnings","messages",None,"produced"),
        ],
        ("protein","aggregates","sum") => &[
            ("/*/value","decimal text",None,"produced"),
            ("/*/count","integer",Some("row"),"produced"),
        ],
        ("protein","aggregates","count") => &[
            ("/*/count","integer",Some("row"),"produced"),
        ],
        _ => &[],
    }
}

pub(super) fn describe(owner:&str, family:&str, member:&str, contract:&Value) -> Value {
    let mut fields = Fields::<Value>::new();
    let delivery = if matches!(family,"area-events" | "desktop-events" | "media-events") {
        "event"
    } else {
        "value"
    };
    let frame = match (family,member) {
        ("desktop-reads","bench/position") | ("bench","bench/target") => Some("rail axis"),
        ("design","desk") | ("desk",_) => Some("delegated room"),
        ("design","imported") | ("imported",_) => Some("imported copy"),
        ("area-events",_) => Some("area membership"),
        _ => None,
    };
    for &(path,projection,unit,phase) in layout(owner,family,member) {
        let conversion = match projection {
            "number" | "integer" => "direct when finite and exact",
            "nullable number" | "nullable integer" => "require presence before numeric conversion",
            "counter string" | "nullable counter string" | "decimal text" | "nullable decimal" =>
                "explicit precision conversion required",
            "flag" | "nullable flag" => "condition flag",
            _ => "typed value only",
        };
        fields.insert(path.to_owned(),json!({
            "direction":"output","delivery":delivery,"allowed_delivery":[delivery],
            "projection":projection,"conversion":conversion,"unit":unit,"frame":frame,
            "authority":contract["authority"],"receipt_stage":phase,
            "tested_destinations":[],"range":null,
        }));
    }
    if family=="media-events" && let Some(payload)=contract["arguments"].as_object() {
        for (name,field) in payload { fields.insert(format!("/{name}"),field.clone()); }
    }
    let shape = if !fields.is_empty() {
        "Pinned paths below. Optional values require a valid owner observation."
    } else if family=="desktop-events" {
        "Edge only. This event has an empty object payload."
    } else if matches!(family,"form-ops"|"form-triggers"|"form-effects"|"port-conversions"|"port-causality") {
        "Nested form or Link. Read the complete containing Laboratory operation."
    } else {
        "Read the containing operation and current owner offer. No standalone output shape is asserted."
    };
    json!({"fields":fields,"shape":shape,"receipt":"Owner-local result before any model conversion or condition projection"})
}
