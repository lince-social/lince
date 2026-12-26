use super::*;

pub(super) fn deployments(owner: &str, family: &str, member:&str) -> &'static [(&'static str, &'static str)] {
    match (owner, family) {
        ("desktop","sync-organ") if matches!(member,"Cameras"|"ScanCamera") =>
            &[("desktop","park")],
        ("desktop","fiote-voice") if matches!(member,"Devices"|"EndConversation"|"Check"|"Example"|"Listen"|"Read") =>
            &[("desktop","park")],
        ("desktop","insight-panel") if matches!(member,"download"|"restart") =>
            &[("desktop","nested"),("desktop","null")],
        ("desktop","insight-update") if member=="download-and-restart" =>
            &[("desktop","nested"),("desktop","null")],
        ("desktop","insight") if member=="download-update" =>
            &[("desktop","nested"),("desktop","null")],
        ("desktop", "media-request") if member != "Library" => &[("desktop","park")],
        ("desktop", "speech") if member != "Inspect" => &[("desktop","park")],
        ("desktop", "call" | "call-start") => &[("desktop","park")],
        ("engine", _) if mounted_scene(family,member) =>
            &[("desktop", "nested"), ("desktop", "park"), ("desktop", "null")],
        ("desktop", "display") if member != "identify" => &[("desktop", "park")],
        ("desktop", "desktop-mode" | "desktop-session") => &[("desktop","park")],
        ("desktop", "desktop-preferences") if matches!(member,"mode"|"tablet"|"forget-tablet"|"display") =>
            &[("desktop","park")],
        ("desktop", "desktop-opening") if matches!(member,"probe"|"reapply") =>
            &[("desktop","park")],
        ("desktop", "presentation" | "shortcuts" | "workspace" | "settings" | "files") =>
            &[("desktop", "nested"), ("desktop", "park")],
        ("desktop" | "design", _) =>
            &[("desktop", "nested"), ("desktop", "park"), ("desktop", "null")],
        ("laboratory", "laboratory-members") if matches!(member,"form"|"ports"|"library") =>
            &[("cell", "engine")],
        ("laboratory", "form-ops" | "form-triggers" | "form-effects" | "port-conversions" | "port-causality") =>
            &[("cell", "engine")],
        ("laboratory", _) => &[("cell", "private-worker"), ("cell", "attached-worker")],
        ("services", _) => &[("cell", "transport")],
        _ => &[("cell", "engine")],
    }
}

fn mounted_scene(family:&str,member:&str)->bool {
    matches!(family,"scene"|"scene-operations") || (family=="canvas" && member=="scene")
}

pub(super) fn path(owner: &str, family: &str) -> &'static str {
    match (owner, family) {
        ("desktop", "bench" | "motions" | "group-selectors") =>
            "interface/src/driver/bench_castle/owner.rs::perform",
        ("desktop", "document" | "component" | "properties") =>
            "interface/src/geist/document.rs::invoke",
        ("desktop", "presentation") => "interface/src/geist/presentation.rs::invoke",
        ("desktop", "appearance") => "interface/src/theme/live.rs::invoke",
        ("desktop", "files") => "interface/src/geist/files.rs::invoke",
        ("desktop", "display") => "interface/src/geist/display.rs::invoke",
        ("desktop","topology"|"board-arrangement")=>"interface/src/geist/canvas.rs::invoke",
        ("desktop","fiote-voice")=>"interface/src/geist/voice.rs::invoke",
        ("desktop","area-drawing")=>"interface/src/geist/canvas.rs::draw",
        ("desktop","insight"|"insight-control"|"insight-panel"|"insight-update")=>
            "interface/src/geist/insight.rs::invoke",
        ("desktop","space-configuration"|"space-map"|"space-navigation"|"space-view")=>
            "interface/src/geist/spaces.rs::invoke",
        ("desktop","simulation-native"|"simulation-command")=>"interface/src/geist/simulation.rs::invoke",
        ("desktop", "desktop-mode") => "interface/src/geist/preferences/mode.rs::invoke",
        ("desktop", "desktop-preferences" | "desktop-opening" | "desktop-session") =>
            "interface/src/geist/preferences.rs::invoke",
        ("desktop", name) if sync_panel::families().contains(&name) => "interface/src/geist/sync.rs::invoke",
        ("desktop", "studio" | "controller" | "controller-file" | "controller-service") =>
            "interface/src/driver/geist/owner.rs::invoke",
        ("desktop", "media-request" | "speech" | "video" | "call" | "call-start") =>
            "interface/src/geist/media_controls.rs::invoke",
        ("desktop", "organ" | "castle" | "transfer-simulation") => "interface/src/geist/features.rs::invoke",
        ("desktop", "placement" | "mesh") => "interface/src/canvas_host/topology/behavior.rs::perform",
        ("desktop", "controls") => "interface/src/geist/control.rs::invoke",
        ("desktop", "desktop-reads") => "interface/src/geist.rs::handle",
        ("desktop", "desktop-events") => "interface/src/geist/events.rs::emit",
        ("desktop", "area-events") => "interface/src/geist/area.rs::crossing",
        ("desktop", "media-events") => "interface/src/geist/media.rs::event",
        ("desktop", "media" | "media-adapters" | "media-instructions" | "media-patches") =>
            "interface/src/geist/media.rs::invoke",
        ("desktop", "builders") => "interface/src/store.rs::declare_in",
        ("desktop", _) => "interface/src/geist/workspace.rs::invoke",
        ("laboratory", "jobs" | "methods") => "cell/src/geist/lab/training.rs::training",
        ("laboratory", "form-ops" | "form-triggers" | "form-effects" | "port-causality") =>
            "laboratory/src/geist/logic.rs::form",
        ("laboratory", "port-conversions") => "laboratory/src/geist/logic.rs::ports",
        ("laboratory", "site" | "site-edits") => "cell/src/geist/lab/sites.rs::site",
        ("laboratory", "engineering" | "engineering-edits" | "ecad-prototype" | "ecad-fork") =>
            "laboratory/src/geist/engineering/document.rs::evaluate",
        ("laboratory", "experiments") => "laboratory/src/geist/scenarios/study.rs::evaluate",
        ("laboratory", "studies") => "laboratory/src/geist/study.rs::run",
        ("laboratory", "model") => "cell/src/geist/lab.rs::model",
        ("laboratory", _) => "cell/src/geist/lab.rs::command",
        ("design", "desk") => "interface/src/geist/design/edits.rs::invoke",
        ("design", "imported") => "interface/src/geist/design/edits.rs::copy_edit",
        ("design", "simulation" | "simulation-edits" | "simulation-reads") =>
            "interface/src/geist/design/simulation.rs::dispatch",
        ("design", _) => "interface/src/geist/design.rs::perform",
        ("services", "replies") => "cell/src/geist/services.rs::page",
        ("services", _) => "cell/src/geist/services.rs::dispatch",
        ("protein", _) => "cell/src/geist/owners.rs::query",
        ("geist", "owner-modes") => "engine/src/geist/declaration.rs::register_declaration",
        ("geist", "geist") => "cell/src/geist.rs::request",
        ("geist", "media-progress") => "nucleus/src/geist/stream/replies.rs::receive",
        ("geist", "delivery" | "media-formats" | "media-pixels" | "media-samples" | "overflow") =>
            "nucleus/src/geist/stream.rs::validate",
        ("geist", _) => "nucleus/src/geist/graph.rs::prepare",
        ("engine", "karma" | "inputs" | "triggers") => "karma/src/program/evaluate.rs::evaluate_program",
        ("engine", "karma-inputs") => "engine/src/karma_history.rs::geist_arguments",
        ("engine", "karma-actions") => "engine/src/karma_geist/delivery.rs::execute_karma_geist",
        ("engine", "canvas" | "canvas-components" | "canvas-settings" | "mutation" | "scene" | "scene-operations") =>
            "engine/src/canvas.rs::canvas_action",
        ("engine", _) => "engine/src/actions/dispatch.rs::dispatch_action",
        _ => unreachable!("Classify owner before deriving a route"),
    }
}

fn subject<'a>(family: &'a str, member: &str) -> &'a str {
    match family {
        "desktop-events" | "controls" => "control",
        "area-events" => "area and member placement",
        "desktop-reads" => "visible presentation",
        "motions" | "bench" | "group-selectors" => "bench occurrence",
        "items" | "builders" => "placed item",
        "placement" | "mesh" => "placement and selected mesh",
        "organ" => "local component library",
        "files" => "mounted File Explorer and writable grant",
        "display" => "current arrangement of connected displays",
        "board-arrangement" => "saved Kanban placement in the active workspace",
        "topology" if member=="undo"=>"global-scene-history with the current editor UID in args.editor",
        "shortcuts" if matches!(member,"edit.undo"|"edit.redo")=>"global-scene-history with empty part",
        "workspace" if member=="run-command"=>"global-scene-history for undo and redo, otherwise empty subject and part",
        "topology" => "saved topology placement in the active workspace",
        "area-drawing" => "active workspace UID and complete outline in logical pixels",
        "insight-control" => "Record UID and index in its current declared controls",
        "fiote-voice" => "mounted local Fiote Assistant with one protected selection",
        "insight" if member=="record-control" => "current Record control selection",
        "insight" if member.starts_with("sync-") => "local sync diagnostic history",
        "insight"|"insight-panel"|"insight-update" => "local Information service",
        "space-configuration" => "mounted Configuration panel",
        "space-map" => "mounted Map sources panel",
        "space-navigation"|"space-view" => "mounted Map placement",
        "simulation-native"|"simulation-command"=>"mounted Simulation Castle",
        "appearance" if matches!(member,"profile"|"profile-token") => "independent local profile decision",
        "appearance" => "named input and palette on one mounted Sand",
        "desktop-preferences" => "local desktop preferences and prepared program drafts",
        "desktop-opening" => "opening rules of the current desktop",
        "desktop-mode" => "named Park output and its current trial",
        "desktop-session" => "Park automation grant or active capture session",
        name if sync_panel::families().contains(&name) => "mounted Sync placement and matching panel page",
        "studio" | "controller" | "controller-file" | "controller-service" => "mounted Laboratory placement with Geist studio open",
        "media-request" | "speech" => "mounted media panel and current device session",
        "video" => "mounted Video Castle",
        "call" => "active conversation controls",
        "call-start" => "conversation placement, selected thread and Person",
        "castle" => "saved selection",
        "transfer-simulation" => "transfer preview",
        "imported" => "private scene branch and copy path",
        "desk" => "live desk grant",
        "simulation" | "simulation-edits" | "simulation-reads" => "private simulation",
        "form-ops" | "form-triggers" | "form-effects" => "checked kernel form",
        "port-causality" | "port-conversions" => "typed port",
        "settings" | "workspace" | "shortcuts" | "selection" => "workspace",
        "media" | "media-adapters" | "media-instructions" | "media-patches" | "media-events" => "Square",
        "scene" | "scene-operations" | "document" => "scene document",
        "component" | "properties" => "component part",
        "canvas" | "canvas-components" | "canvas-settings" | "mutation" => "canvas",
        "protein" | "orders" | "predicates" | "aggregates" | "grouping" | "link-endpoints"
        | "link-directions" | "date-fields" | "date-comparisons" => "permitted projection",
        "karma" | "inputs" | "triggers" | "karma-actions" | "karma-inputs" => "Rule",
        "site" | "site-edits" => "private site branch",
        "jobs" | "methods" => "training job",
        "replies" if member=="notifications" => "local operator, empty subject",
        "services.command" => "local Command Record and its private run journal",
        "services" | "replies" | "services.fiote" | "services.connections" | "services.speech" | "services.voice" => "service stream",
        "engine" => "native Action subject",
        _ => family,
    }
}

pub(super) fn address(family: &str, member: &str) -> Option<String> {
    if sync_panel::families().contains(&family) { return Some(format!("{family}/{member}")); }
    match family {
        "workspace" | "component" | "document" | "presentation" | "organ" | "castle" | "transfer-simulation"
        | "files" | "display"
        | "board-arrangement" | "topology" | "area-drawing"
        | "insight" | "insight-control" | "insight-panel" | "insight-update" | "fiote-voice"
        | "space-configuration" | "space-map" | "space-navigation" | "space-view"
        | "simulation-native" | "simulation-command"
        | "desktop-preferences" | "desktop-opening" | "desktop-mode" | "desktop-session" | "appearance"
        | "studio" | "controller" | "controller-file" | "controller-service"
        | "media-request" | "speech" | "video" | "call" | "call-start"
        | "placement" | "mesh" | "imported" | "desk" | "simulation" => Some(format!("{family}/{member}")),
        "simulation-edits" => Some(format!("simulation/edit/{member}")),
        "simulation-reads" => Some(member.into()),
        "form-ops" | "form-triggers" | "form-effects" | "port-causality" => Some("form".into()),
        "port-conversions" => Some("ports".into()),
        "shortcuts" => Some(format!("command/{member}")),
        "desktop-reads" | "laboratory-members" | "selection" | "bench" | "media" | "engine"
            | "protein" | "services" | "design" | "controls" => Some(member.into()),
        "replies" if member=="notifications" => Some("notifications".into()),
        "replies" => Some("events".into()),
        "media-events" | "desktop-events" => Some("event".into()),
        "area-events" => Some("area-event".into()),
        "items" => Some("workspace/add-item".into()),
        "settings" => Some("workspace/set".into()),
        "properties" => Some("component/set".into()),
        "motions" => Some("bench/motion".into()),
        "group-selectors" => Some("bench/group".into()),
        "site" | "site-edits" => Some("site".into()),
        "jobs" | "methods" => Some("train".into()),
        "model" => Some("model".into()),
        "engineering" | "engineering-edits" | "ecad-prototype" | "ecad-fork" | "experiments" | "studies" => Some("study".into()),
        "scene" | "scene-operations" | "canvas" | "canvas-components" | "canvas-settings" | "mutation" =>
            Some("canvas".into()),
        _ => inventory()[family]["parent"]["member"].as_str().map(str::to_owned),
    }
}

pub(super) fn restriction(family: &str, member: &str) -> Option<&'static str> {
    if inventory()[family]["metadata"][member]["private_preparation"]==true {
        return Some("Prepare the exact operation on the mounted panel. Only null args are allowed.");
    }
    if sync_panel::families().contains(&family) && sync_panel::private(family,member) {
        return Some("Requires direct one-use preparation on the panel. Only null args cross the binding.");
    }
    match (family, member) {
        ("mutation","owner-edit")=>Some("Requires the registered local editor and its one-use proposal. Unavailable to saved bindings."),
        ("topology","undo")=>Some("Requires a global-scene-history grant and review at the current scene version"),
        ("shortcuts","edit.undo"|"edit.redo")=>Some("Requires explicit global-scene-history authority"),
        ("workspace","run-command")=>Some("Undo and redo require explicit global-scene-history authority"),
        ("insight","check-updates"|"download-update"|"automatic-updates")
        | ("insight-panel","check"|"download"|"automatic"|"restart") | ("insight-update",_) =>
            Some("One direct Information page permission for this operation and service state, valid up to 60 seconds"),
        ("replies", "notifications") => Some("Local operator only, unavailable to assistant turns"),
        ("services.fiote", "AgentPermission" | "AgentQuestionAnswer") =>
            Some("Only the operator can answer a pending question or grant permission in the direct session"),
        ("services.connections", "replace-key") =>
            Some("Only the operator can replace an API key in the direct session"),
        ("services.speech", "ListeningSegment" | "WokenSegment" | "StartLocal" | "StartEndpoint") =>
            Some("Raw recordings belong to the local speech session and cannot be placed in a binding"),
        ("services", "session_authenticate" | "signed_act" | "live_login") =>
            Some("Identity proof belongs to the authenticated service session"),
        ("geist", "register-owner" | "withdraw-owner") =>
            Some("Changing a native provider requires the direct operator"),
        ("geist", "invoke" | "install" | "change" | "list" | "coverage" | "history" | "inspect"
            | "replay" | "describe") => None,
        ("geist", _) => Some("Management request only. It is outside the delegated decision language"),
        ("builders", _) => Some("Creation or restoration chooses the builder. No direct lifecycle invocation"),
        _ => None,
    }
}

fn scoped_handler(family: &str, member: &str) -> Option<&'static str> {
    match (family, member) {
        ("replies","notifications") => Some("engine/src/lib.rs::notifications"),
        ("replies","present_component") => Some("engine/src/component_presentation.rs::present_component"),
        ("desktop-reads", "bench" | "bench/position" | "bench/group") =>
            Some("interface/src/driver/bench_castle/owner.rs::perform"),
        ("desktop-reads", "media") => Some("interface/src/geist/media.rs::read"),
        ("desktop-reads", "event") => Some("interface/src/geist/events.rs::read"),
        ("desktop-reads", "area-event") => Some("interface/src/geist/area.rs::read"),
        ("desktop-reads", "control") => Some("interface/src/geist/control.rs::read"),
        ("desktop-reads", "appearance") => Some("interface/src/theme/inspect.rs::read"),
        ("desktop-reads", "component" | "document") => Some("interface/src/geist/document.rs::read"),
        ("desktop-reads", "window") => Some("interface/src/geist/presentation.rs::inspect"),
        ("desktop-reads", "item") => Some("interface/src/geist/workspace.rs::inspect"),
        ("desktop-reads", "organ" | "castle") => Some("interface/src/geist/features.rs::read"),
        ("desktop-reads", "placement") | ("placement" | "mesh", _) =>
            Some("interface/src/geist/features.rs::dispatch"),
        ("desktop-reads", "workspace") => Some("interface/src/geist/workspace.rs::read"),
        ("desk", _) | ("design", "desk") => Some("interface/src/geist/design/edits.rs::desk"),
        ("design", "imported") => Some("interface/src/geist/design/edits.rs::inspect_copy"),
        ("imported", _) => Some("interface/src/geist/design.rs::perform"),
        ("simulation", _) => Some("simulation/src/worker.rs::handle"),
        ("simulation-edits", _) => Some("simulation/src/proposal.rs::action"),
        ("laboratory-members", "form" | "ports") => Some("cell/src/geist/lab.rs::read"),
        ("port-conversions", _) => Some("kernel/src/ports.rs::check"),
        ("form-ops", _) => Some("kernel/src/form.rs::evaluate"),
        ("form-triggers" | "form-effects" | "port-causality", _) => Some("kernel/src/form.rs::check"),
        ("items", _) => Some("interface/src/store.rs::declare_in"),
        ("files", _) => Some("interface/src/adapter/files/operations.rs::commit"),
        ("display", _) => Some("interface/src/desktop_settings/arrangement.rs::perform"),
        ("desktop-reads", "display") => Some("interface/src/geist/display.rs::snapshot"),
        ("engine", "canvas") => Some("engine/src/canvas.rs::canvas_action"),
        ("karma" | "inputs" | "triggers", _) => Some("karma/src/program/evaluate/node.rs::evaluate_node"),
        ("karma-actions", _) => Some("cell/src/geist.rs::invoke"),
        ("karma-inputs", _) => Some("engine/src/karma_history.rs::validate_geist_arguments"),
        ("geist","rule") => Some("cell/src/geist/rules.rs::create_rule"),
        ("geist","link-rule") => Some("cell/src/geist/rules.rs::link_rule"),
        ("geist","output-signal") => Some("cell/src/geist/rules.rs::output_signal"),
        _ => None,
    }
}

pub(super) fn key(owner: &str, family: &str, member: &str) -> Result<String,String> {
    digest(&(owner, subject(family, member), family, member, 1u32))
}

pub(super) fn enrich(row: &mut Value, owner: &str, family: &str, member: &str) -> Result<(), String> {
    let declaration = &inventory()[family];
    let native = &declaration["metadata"][member];
    let key = key(owner, family, member)?;
    let scope = subject(family, member);
    let address = address(family, member);
    let mut scopes = Vec::new();
    for (client, backend) in deployments(owner, family, member) {
        scopes.push(json!({"id":digest(&(&key,client,backend))?,"client":client,"backend":backend}));
    }
    let mut routes = Vec::new();
    let mut add = |kind: &str, handler: &str| -> Result<(), String> {
        let (file, symbol) = handler.split_once("::").ok_or("Missing route handler")?;
        let linked = [owner, "shared"].into_iter().any(|name|
            handlers()[name][file].as_array().is_some_and(|s| s.iter().any(|v| v == symbol)));
        routes.push(json!({
            "id":digest(&(&key,kind,handler))?, "source":declaration["declaration"],"kind":kind,
            "handler":handler,"linked":linked,"operation":address,
            "clients":scopes.iter().map(|v| &v["id"]).collect::<Vec<_>>()
        }));
        Ok(())
    };
    let entry = match (family, member) {
        ("replies","notifications") => "cell/src/geist/services.rs::handle",
        ("design", "desk") => "interface/src/geist/design/edits.rs::invoke",
        ("desktop-reads", "display") => "interface/src/geist/display.rs::invoke",
        ("desktop-preferences", "arrangement") => "interface/src/geist/display.rs::invoke",
        ("desktop-preferences", "mode") => "interface/src/geist/preferences/mode.rs::invoke",
        ("insight-panel","park-waits"|"checks-disabled") => "interface/src/geist/insight.rs::read",
        ("insight-control",_)|("insight","record-control"|"sync-keep"|"sync-history"|"sync-clear")=>
            "interface/src/geist/insight.rs::run",
        _ => path(owner, family),
    };
    add("owner", entry)?;
    if family=="fiote-voice" {
        add("protected Assistant","fiote-castle/src/session.rs::builder")?;
        add("operator selection","fiote-castle/src/session/voice/permission.rs::mount")?;
        add("one-use permission","fiote-castle/src/session/voice/permission.rs::reserve")?;
        if member=="Import" {
            add("file selection","fiote-castle/src/session/assistant.rs::pick")?;
            add("picker receipt","fiote-castle/src/session/assistant.rs::mount")?;
            add("private grant","fiote-castle/src/session/voice/permission.rs::selected")?;
        }
        add("live voice state","fiote-castle/src/session/voice/permission.rs::ready")?;
        add("consume","fiote-castle/src/session/voice/permission.rs::dispatch")?;
        if member=="EndConversation" {
            add("end active conversation","fiote-castle/src/session/voice.rs::end_conversation")?;
        } else {
            add("native voice request","fiote-castle/src/session/voice.rs::queue_voice")?;
            add("on release","fiote-castle/src/session/voice/permission.rs::release")?;
        }
        add("native queue","interface/src/adapter/fiote.rs::fiote_run")?;
        add("audio owner","interface/src/adapter/fiote/audio.rs::run")?;
    }
    if matches!(family,"space-configuration"|"space-map"|"space-navigation"|"space-view") {
        add("mounted endpoint","interface/src/geist/spaces.rs::endpoint")?;
        add("review","interface/src/geist/spaces.rs::check")?;
        if declaration["metadata"][member]["private_preparation"]==true {
            add("local preparation","interface/src/geist/spaces.rs::mount")?;
        } else {
            add("public request","interface/src/geist/spaces.rs::parse")?;
        }
        add("native delivery","interface/src/geist/spaces.rs::dispatch")?;
        add("mounted request",match (family,member) {
            ("space-configuration",_)=>"spaces/src/configuration.rs::request",
            ("space-map",_)=>"spaces/src/map.rs::request",
            ("space-navigation",_)=>"spaces/src/map/navigation.rs::nav_job",
            ("space-view","Feed"|"Paint")=>"spaces/src/map/castle.rs::refresh",
            ("space-view",_)=>"spaces/src/map/castle.rs::run",
            _=>unreachable!(),
        })?;
    }
    if matches!(family,"simulation-native"|"simulation-command") {
        add("native arguments","interface/src/geist/simulation.rs::describe")?;
        add("mounted Castle","interface/src/geist/simulation.rs::register")?;
        add("current draft","spaces/src/simulation/controls.rs::review")?;
        add("queued command","spaces/src/simulation/controls.rs::submit")?;
        add("cancel","interface/src/geist/simulation.rs::retire")?;
    }
    if matches!(family,"insight"|"insight-control"|"insight-panel"|"insight-update") {
        add("typed request","interface/src/geist/insight.rs::argument")?;
        if entry=="interface/src/geist/insight.rs::run" {
            add("native action","interface/src/geist/insight.rs::data_action")?;
            add("review","interface/src/adapter/insight.rs::prepare")?;
            add("apply","interface/src/adapter/insight.rs::perform")?;
            match member {
                "sync-keep"|"sync-history"=>add("retention","engine/src/sync_service.rs::set_sync_history_policy")?,
                "sync-clear"=>add("clear reviewed history","store/src/sync_activity.rs::clear_reviewed")?,
                _=>{
                    add("current control","interface/src/adapter/insight.rs::record_change")?;
                    if member!="quantity" {add("allowed change","interface/src/adapter/insight.rs::declared_change")?;}
                }
            }
        } else {
            add("visible Information rows","insight/src/information.rs::controls")?;
            if matches!(member,"park-waits"|"checks-disabled") {
                add("visibility","interface/src/geist/insight/updates.rs::marker")?;
            } else {
                add("operator-only control","insight/src/information.rs::update_controls")?;
                add("one-use permission","interface/src/geist/insight/updates.rs::install")?;
                add("consume","interface/src/geist/insight/updates.rs::invoke")?;
                if member=="restart" {
                    add("save before restart","interface/src/insight.rs::restart_when_saved")?;
                } else {
                    add("update command","interface/src/adapter/insight.rs::update_command")?;
                    add("native queue","cell/src/information.rs::request_reviewed")?;
                    add("checked service","utils/src/self_update.rs::run_checked_watch_loop")?;
                    add("candidate guard","cell/src/information.rs::accept")?;
                    add("service","cell/src/information.rs::handle")?;
                }
            }
        }
    }
    if family=="area-drawing" {
        add("complete gesture","interface/src/area_draw.rs::finished")?;
        add("area delivery","workspace/src/areas.rs::create")?;
    }
    if matches!(family,"topology"|"board-arrangement") {
        add("placement dispatch","interface/src/geist/features.rs::dispatch")?;
        add("placement and history scope","interface/src/geist/canvas.rs::placement")?;
        add("scene owner","interface/src/canvas_host/topology/behavior.rs::perform")?;
        add("reviewed canvas","interface/src/canvas_host/topology/behavior/canvas.rs::perform")?;
        if family=="board-arrangement" {
            add("board edits","interface/src/canvas_host/kanban/arrange.rs::plan")?;
        } else {
            add("typed topology","interface/src/canvas_host/topology/behavior/typed.rs::topology")?;
            add("selection","interface/src/canvas_host/topology.rs::check_material_selection")?;
            match member {
                "read"=>add("scene projection","interface/src/canvas_host/topology/behavior/canvas.rs::read")?,
                "collect-variants"=>{
                    add("reviewed packages","interface/src/canvas_host/topology/copies.rs::inventory")?;
                    add("retire","interface/src/canvas_host/topology/copies.rs::retire")?;
                }
                "mesh-copies"=>{
                    add("target check","interface/src/canvas_host/topology/copies.rs::checked_targets")?;
                    add("copy changes","interface/src/canvas_host/topology/copies.rs::edit_targets")?;
                }
                "undo"=>{
                    add("reviewed undo","interface/src/adding.rs::undo_at")?;
                    add("checked journal","journal/src/service.rs::undo_at")?;
                }
                _=>add("topology edits","interface/src/canvas_host/topology.rs::edit")?,
            }
        }
    }
    if matches!(family,"simulation"|"simulation-edits"|"simulation-reads") {
        add("private arguments","interface/src/geist/design/simulation.rs::signatures")?;
        add("bounded request","interface/src/geist/design/simulation.rs::parse")?;
    }
    if matches!(family,"desktop-mode"|"desktop-preferences"|"desktop-opening"|"desktop-session") {
        add("operation arguments","interface/src/geist/preferences.rs::argument")?;
        add("desktop options","interface/src/geist/preferences.rs::read")?;
        match (family,member) {
            ("desktop-session",_) =>
                add("session authorization","interface/src/geist/preferences.rs::session_change")?,
            ("desktop-mode",_) | ("desktop-preferences","mode") => {
                add("Stage job","interface/src/geist/display.rs::dispatch")?;
                add("display state","interface/src/geist/display.rs::snapshot")?;
                add("available modes","stage/src/stage/input.rs::output_modes")?;
                add("current mode trial","stage/src/stage/input.rs::confirmable_mode_trial")?;
                if matches!(member,"mode"|"try") {
                    add("temporary mode","stage/src/stage/input.rs::try_output_mode")?;
                    add("expiry","stage/src/stage/input.rs::mode_trial_tick")?;
                }
                if matches!(member,"mode"|"keep") {
                    add("confirm mode","stage/src/stage/input.rs::keep_output_mode")?;
                }
                if matches!(member,"mode"|"revert") {
                    add("restore mode","stage/src/stage/input.rs::revert_output_mode")?;
                }
            }
            ("desktop-preferences","arrangement") => {
                add("arrangement","interface/src/geist/preferences.rs::arrangement")?;
                add("Stage job","interface/src/geist/display.rs::dispatch")?;
                add("arrangement effect","interface/src/desktop_settings/arrangement.rs::perform")?;
            }
            ("desktop-opening",_) | ("desktop-preferences","opening") => {
                add("settings authorization","interface/src/geist/preferences/changes.rs::resolve")?;
                add("opening rules","interface/src/geist/preferences/changes.rs::opening")?;
            }
            ("desktop-preferences","program"|"external") => {
                add("settings authorization","interface/src/geist/preferences/changes.rs::resolve")?;
                add("local draft","interface/src/geist/preferences/pending.rs::install")?;
                add("current row","interface/src/geist/preferences/pending.rs::current")?;
                add("operator selection","interface/src/geist/preferences/pending.rs::verify")?;
            }
            ("desktop-preferences",_) =>
                add("settings authorization","interface/src/geist/preferences/changes.rs::resolve")?,
            _=>{}
        }
    }
    if owner=="services" {
        add("transport signature","transport/src/protocol/arguments.rs::frame_arguments")?;
    }
    if matches!(family, "services.fiote" | "services.connections" | "services.speech" | "services.voice") {
        add("request signature","fiote/src/communication/requests.rs::arguments")?;
        add("local session","transport/src/session.rs::handle_protocol")?;
    }
    if family=="services.command" {
        add("check command","transport/src/terminal/commands.rs::request")?;
        add("operation","transport/src/terminal/commands.rs::handle")?;
        if member=="run" { add("launch","transport/src/terminal/commands.rs::start")?; }
    }
    if family=="engine.command-configuration" {
        add("configuration","engine/src/commands.rs::save_command")?;
        add("readback","engine/src/commands.rs::command_definition")?;
    }
    if let Some(handler)=match family {
        "engine.trust-analysis"=>Some("engine/src/trust_analysis/commands.rs::trust_analysis_command"),
        "engine.trust-claims"=>Some("engine/src/trust_analysis/claims.rs::profile_claim_command"),
        "engine.trust-recipes"=>Some("engine/src/trust_analysis/summaries.rs::claim_recipe_command"),
        "engine.trust-remote"=>Some("engine/src/trust_analysis/remote/commands.rs::remote_trust_command"),
        "engine.trust-serving"=>Some("engine/src/trust_analysis/serving.rs::evidence_serving_command"),
        "engine.trust-custody"=>Some("engine/src/trust_analysis/custody.rs::evidence_custody_command"),
        "engine.transfer-receipt"=>Some("engine/src/transfer_receipts/commands.rs::transfer_receipt_command"),
        "engine.receipt-delivery"=>Some("engine/src/transfer_receipts/delivery.rs::receipt_delivery_command"),
        _=>None,
    } {
        add("subcommand",handler)?;
    }
    if family=="engine.workspace-record-edit" {
        add("preview","engine/src/workspace_sync.rs::workspace_preview_on")?;
        add("validate","engine/src/workspace_sync/edit.rs::validate")?;
        add("stage edits","engine/src/workspace_sync/edit.rs::stage_workspace_edits")?;
    }
    if sync_panel::families().contains(&family) {
        add("public request","interface/src/geist/sync/typed.rs::parse")?;
        add("private preparation","interface/src/geist/sync.rs::prepare")?;
        add("release","interface/src/geist/sync.rs::release")?;
        add("dispatch","sync/src/lib.rs::dispatch")?;
        add("delivery","interface/src/sync.rs::take")?;
    }
    if matches!(family,"media-request"|"speech"|"video"|"call"|"call-start") {
        add("mounted owner","media-components/src/mounted.rs::route")?;
        if family=="call-start" { add("explicit inputs","media-components/src/calls.rs::reviewed")?; }
        if !matches!((family,member),("video",_)|("speech","Inspect")|("media-request","Library")) {
            add("operator grant","interface/src/geist/media_controls.rs::permit")?;
            add("ticket validation","interface/src/geist/media_controls.rs::consume")?;
            add("withdraw","interface/src/geist/media_controls.rs::revoke")?;
        }
    }
    if (family, member) == ("replies","present_component") {
        add("receipt","engine/src/component_presentation.rs::with_component_receipt")?;
    }
    if let Some(handler) = scoped_handler(family, member) { add("dispatch", handler)?; }
    if family=="karma-actions" {
        add("grant","engine/src/karma_geist.rs::revalidate_karma_geist")?;
        add("recovery","engine/src/karma_geist/delivery.rs::recover_karma_geist")?;
        if matches!(member,"start"|"stop") {
            add("schedule","cell/src/geist/lifecycle.rs::control")?;
            add("delivery","cell/src/geist/lifecycle.rs::commit_control")?;
        }
    }
    if matches!(family,"karma"|"inputs"|"triggers") {
        add("program proof","karma/src/program/proof.rs::prove_program")?;
        if family=="inputs" {
            add("input contract","karma/src/program/proof/operation/sources.rs::validate_input_source")?;
        } else if family=="triggers" {
            add("trigger contract","karma/src/program/proof/operation/sources.rs::validate_trigger_source")?;
        }
        if family=="triggers" || (family=="inputs" && member!="parameter") {
            add("frozen occurrence","karma/src/program/evaluate/node.rs::boundary_value")?;
        }
    }
    if matches!(family,"canvas"|"canvas-components"|"canvas-settings"|"mutation"|"scene"|"scene-operations") {
        add("host registration","engine/src/canvas.rs::register_canvas")?;
        add("validation","nucleus/src/canvas/validation/requests.rs::validate")?;
        if family!="canvas" || member!="registry" {
            add("host request","engine/src/canvas.rs::dispatch")?;
            if mounted_scene(family,member) {
                add("attached canvas","interface/src/canvas_host.rs::action")?;
                add("published scene","interface/src/scene_doc/canvas.rs::dispatch")?;
            } else {
                add("readback","nucleus/src/canvas/state.rs::handle")?;
            }
        }
        if family=="mutation" && member=="owner-edit" {
            add("registered editor","interface/src/canvas_host/editor.rs::commit_editor")?;
            add("guard and receipt","nucleus/src/canvas/state.rs::accept_owner_edit")?;
        } else if matches!(family,"mutation"|"canvas-components"|"canvas-settings")
            || (family=="canvas" && member=="mutate") {
            add("guard and receipt","nucleus/src/canvas/state.rs::mutate")?;
            add("native edit","nucleus/src/canvas/state/mutation.rs::apply")?;
        }
    }
    if family == "display" || (family == "desktop-reads" && member == "display") {
        add("Stage job","interface/src/geist/display.rs::dispatch")?;
        add("current preview","stage/src/stage/displays.rs::confirmable_arrangement")?;
    }
    if family == "display" {
        add("manual change","interface/src/desktop_settings/arrangement.rs::carry_out")?;
        add("request","interface/src/geist/display.rs::requested")?;
        add("receipt","interface/src/desktop_settings/arrangement.rs::publish")?;
        match member {
            "identify" => {},
            "test" => add("validate","stage/src/stage/displays.rs::test_arrangement")?,
            "preview" => add("trial","stage/src/stage/displays.rs::try_arrangement")?,
            "keep" => add("confirm","stage/src/stage/displays.rs::keep_arrangement")?,
            "revert" => add("restore","stage/src/stage/displays.rs::revert_arrangement")?,
            _ => return Err(format!("Classify display operation {member}")),
        }
    }
    if family == "files" {
        add("manual change","interface/src/adapter/files.rs::change")?;
        add("discovery","interface/src/geist/files.rs::discover")?;
        add("resolve","interface/src/geist/files.rs::operation")?;
        add("grant","interface/src/adapter/files/operations.rs::prepare_change")?;
        add("guard","interface/src/adapter/files/operations.rs::reviewed")?;
        add("receipt","interface/src/geist/files.rs::receipt")?;
    }
    if matches!(family, "bench"|"motions"|"group-selectors") {
        add("mechanical contract", "nucleus/src/geist/mechanics.rs::validate")?;
    }
    if family == "desk" {
        add("receipt", "interface/src/geist/design/edits.rs::desk_receipt")?;
    }
    if family == "shortcuts" {
        add("native command", "interface/src/commands.rs::program_command")?;
        add("shortcut", "interface/src/commands.rs::stage_bindings")?;
    }
    if family == "builders" {
        add("restore", "interface/src/store.rs::declare_base")?;
        add("withdraw", "interface/src/store.rs::forget")?;
    }
    let nested = if owner=="engine" { &declaration["parent"]["member"] } else { &Value::Null };
    let dispatch = if let Some(name) = nested.as_str() {
        &inventory()["engine"]["metadata"][name]["dispatch"]
    } else { &native["dispatch"] };
    let reachable = routes.iter().all(|r| r["linked"] == true)
        && (family != "engine" && nested.is_null() || dispatch.as_array().is_some_and(|a| !a.is_empty()));
    let reason = restriction(family, member);
    let result = outcomes::describe(owner,family,member,&row["contract"]);
    row["contract"]["outputs"] = result;
    row["key"] = json!(key);
    row["subject_kind"] = json!(scope);
    row["wire_declaration"] = declaration["adapter"].clone();
    row["native_fields"] = native["original"].clone();
    row["port_layout"] = native["port"].clone();
    row["action_path"] = declaration["parent"].clone();
    row["dispatch"] = dispatch.clone();
    row["deployments"] = Value::Array(scopes);
    row["routes"] = Value::Array(routes);
    row["source_linked"] = json!(reachable);
    let driver = if matches!(owner,"desktop"|"design") || (owner=="engine" && mounted_scene(family,member)) {
        "interface/src/geist/coverage_tests.rs::attached_desktop_reports_only_observed_native_receipts"
    } else {
        "cell/tests/geist_coverage.rs::drives_independent_native_contracts_and_records_exact_owner_receipts"
    };
    row["expected_cases"] = json!({"positive":format!("{key}/positive"),"refusal":format!("{key}/refusal"),
        "driver":driver});
    row["contract"]["restriction"] = json!(reason);
    row["contract"]["destinations"] = json!({
        "model":if reason.is_some() {"restricted"} else {"requires live offer"},
        "karma":if reason.is_some() {"restricted"} else {"requires live offer"},
        "behavior":if reason.is_some() {"restricted"} else {"requires live offer"},
        "tested":[]
    });
    row["contract"]["action"] = json!({"member":address,"version":1,"owner":owner,
        "requires_parent":!declaration["parent"].is_null(),"direct_management":family=="geist"});
    let mode = match (owner,family,member) {
        ("protein",_,_) | (_, "desktop-reads",_) | (_,"topology","read") |
        (_,"insight-panel","park-waits"|"checks-disabled") |
        (_, "laboratory-members","jobs"|"form"|"ports"|"inspect"|"output"|"library") |
        (_, "form-ops"|"form-effects"|"form-triggers"|"port-conversions"|"port-causality",_) |
        (_, "simulation", "status"|"quantity") | (_, "simulation-reads",_) => "read",
        (_, "design","keep"|"undo"|"writeback") => "action",
        (_, "design",_) => "read",
        (_, "replies","notifications") => "read",
        (_, "area-events"|"media-events"|"desktop-events"|"replies",_) => "event",
        (_, "geist",_) => "management",
        (_, "engine"|"laboratory-members",_) => "owner resolves read or action",
        (_, _, _) if !nested.is_null() => "owner resolves read or action",
        _ if address.is_none() => "parameter",
        _ => "action",
    };
    row["contract"]["action"]["mode"] = json!(mode);
    let mutation = mode=="action" || mode=="owner resolves read or action";
    row["contract"]["lifecycle"] = json!({
        "address":"cell/src/geist/owners.rs::describe",
        "discovery":"cell/src/geist/owners.rs::discover",
        "validation":"cell/src/geist/owners.rs::offer",
        "reading":if matches!(mode,"read"|"event"|"owner resolves read or action") {Some("cell/src/geist/owners.rs::read")} else {None},
        "check":mutation.then_some("cell/src/geist/owners.rs::check"),
        "invoke":mutation.then_some("cell/src/geist/owners.rs::apply"),
        "review":mutation.then_some("cell/src/geist/decisions.rs::review"),
        "refusal":mutation.then_some("cell/src/geist/decisions.rs::refuse"),
        "release":"cell/src/geist/owners.rs::release",
        "history":"cell/src/geist/archive.rs::history",
        "when_absent":match mode {
            "parameter"=>"Use the containing declaration. No standalone invocation.",
            "management"=>"Use the typed supervisor request directly.",
            "read"|"event"=>"A read or event has no independent mutation, review or undo.",
            _=>"A command receipt does not establish a measured outcome. Use the separate owner read."
        }
    });
    row["contract"]["receipt"] = json!({
        "produced":null, "converted":null, "delivered":null, "displayed":null,
        "applied":null, "measured":null, "reason":"No execution evidence in a source page"
    });
    Ok(())
}

