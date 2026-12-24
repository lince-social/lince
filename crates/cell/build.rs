//! Inventory the production declarations at build time. This is deliberately
//! independent of the installed runtime owners, their grants and their UI.
use quote::ToTokens;
use serde_json::{Value, json};
use std::{collections::BTreeMap, env, fs, path::PathBuf};
use syn::{Expr, Item, LitStr, Meta, Token, punctuated::Punctuated, visit::Visit};
include!("src/geist/coverage/families.rs");
#[path = "build/scan.rs"]
mod scan;
#[path = "build/registration.rs"]
mod registration;
#[path = "build/references.rs"]
mod references;

// Most owners declare multiple operation families. Parse each source once.
#[derive(Default)]
struct Sources(BTreeMap<String, syn::File>);

impl Sources {
    fn get(&mut self, relative: &str) -> &[Item] {
        &self
            .0
            .entry(relative.to_owned())
            .or_insert_with(|| {
                let path = PathBuf::from("..").join(relative);
                println!("cargo:rerun-if-changed={}", path.display());
                let source = fs::read_to_string(path)
                    .unwrap_or_else(|e| panic!("Cannot inventory {relative}: {e}"));
                syn::parse_file(&source).unwrap_or_else(|e| panic!("{relative}: {e}"))
            })
            .items
    }
}

fn attribute(attrs: &[syn::Attribute], name: &str) -> Option<String> {
    for attribute in attrs.iter().filter(|a| a.path().is_ident("serde")) {
        let Ok(items) = attribute.parse_args_with(Punctuated::<Meta, Token![,]>::parse_terminated)
        else {
            continue;
        };
        for item in items {
            if let Meta::NameValue(v) = item
                && v.path.is_ident(name)
                && let Ok(s) = syn::parse2::<LitStr>(v.value.into_token_stream())
            {
                return Some(s.value());
            }
        }
    }
    None
}

fn name(text: String, style: Option<&str>) -> String {
    match style {
        None | Some("PascalCase") => text,
        Some("lowercase") => text.to_ascii_lowercase(),
        Some("camelCase") => format!("{}{}", text[..1].to_ascii_lowercase(), &text[1..]),
        Some(style) => {
            let mut out = String::new();
            for c in text.chars() {
                if !out.is_empty() && c.is_ascii_uppercase() {
                    out.push(if style.contains('-') { '-' } else { '_' });
                }
                out.push(c.to_ascii_lowercase());
            }
            if style.starts_with("SCREAMING") {
                out.make_ascii_uppercase();
            }
            out
        }
    }
}

// Keep registry declarations independent of the running clients. Source slots
// identify declarations for comparison only, never a persisted subject.
fn registry(sources: &mut Sources, relative: &str, symbol: &str) -> Value {
    let item = sources
        .get(relative)
        .iter()
        .find_map(|item| match item {
            Item::Const(c) if c.ident == symbol => Some(c),
            _ => None,
        })
        .unwrap_or_else(|| panic!("Missing {relative}::{symbol}"));
    let expr = match item.expr.as_ref() {
        syn::Expr::Reference(r) => r.expr.as_ref(),
        other => other,
    };
    let syn::Expr::Array(array) = expr else {
        panic!("Supply registration adapter for {relative}::{symbol}")
    };
    let elements = array.elems.clone();
    let mut entries = serde_json::Map::new();
    for (slot, entry) in elements.iter().enumerate() {
        let mut resolved = None;
        let (key, source) = if symbol == "TABLE" {
            let syn::Expr::Tuple(row) = entry else {
                panic!("Expected a command declaration")
            };
            let id = syn::parse2::<LitStr>(row.elems[0].to_token_stream())
                .expect("Static command id")
                .value();
            (id, row.elems[2].to_token_stream().to_string())
        } else if matches!(symbol, "MEMBERS" | "ACTIONS" | "EVENTS" | "READS") {
            let id = syn::parse2::<LitStr>(entry.to_token_stream())
                .expect("Static design operation")
                .value();
            (id.clone(), id)
        } else {
            let (source, identity) = registration::identity(sources, relative, symbol, entry);
            resolved = identity;
            (source.clone(), source)
        };
        assert!(
            entries
                .insert(key, json!({"native":source,"slot":slot,"resolved":resolved}))
                .is_none(),
            "Duplicate {relative}::{symbol} entry"
        );
    }
    assert!(!entries.is_empty());
    json!({"declaration":format!("{relative}::{symbol}"),"fields":entries,"registry":true})
}

// The bench checks member names before admitting a change. Read its actual
// guard, independently of the descriptions sent to an attached client.
fn bench(sources: &mut Sources) -> Value {
    const SOURCE: &str = "interface/src/driver/bench_castle/owner.rs";
    let guard = sources
        .get(SOURCE)
        .iter()
        .find_map(|item| match item {
            Item::Fn(f) if f.sig.ident == "perform" => f.block.stmts.iter().find_map(|stmt| {
                if let syn::Stmt::Expr(syn::Expr::Match(m), _) = stmt
                    && m.expr.to_token_stream().to_string().replace(' ', "")
                        == "call.member.as_str()"
                {
                    return Some(m);
                }
                None
            }),
            _ => None,
        })
        .expect("Classify the native bench operation guard");
    let mut entries = serde_json::Map::new();
    for arm in &guard.arms {
        let patterns: Vec<_> = match &arm.pat {
            syn::Pat::Or(or) => or.cases.iter().collect(),
            syn::Pat::Wild(_) => continue,
            p => vec![p],
        };
        for pat in patterns {
            let id = syn::parse2::<LitStr>(pat.into_token_stream())
                .expect("Classify the new bench guard")
                .value();
            assert!(
                entries.insert(id, json!({})).is_none(),
                "Duplicate bench member"
            );
        }
    }
    assert!(!entries.is_empty());
    json!({"declaration":format!("{SOURCE}::perform"),"fields":entries})
}

// The Cell accepts a few selectors before decoding the worker enum (for
// example a job ID instead of a model). Inventory the outer routing guards.
// Inside such a branch, further keys are arguments of that operation.
struct Selectors<'a> {
    argument: &'a str,
    keys: Vec<String>,
}

impl Selectors<'_> {
    fn selector(&self, condition: &Expr) -> Option<String> {
        let Expr::Let(binding) = condition else {
            return None;
        };
        let mut receiver = binding.expr.as_ref();
        while let Expr::MethodCall(call) = receiver {
            if call.method == "get"
                && matches!(call.receiver.as_ref(), Expr::Path(p) if p.path.is_ident(self.argument))
            {
                let key = call.args.first().expect("Empty operation selector");
                return Some(
                    syn::parse2::<LitStr>(key.to_token_stream())
                        .expect("Classify the new Laboratory selector")
                        .value(),
                );
            }
            receiver = call.receiver.as_ref();
        }
        None
    }
}

impl<'ast> Visit<'ast> for Selectors<'_> {
    fn visit_expr_if(&mut self, expr: &'ast syn::ExprIf) {
        if let Some(key) = self.selector(&expr.cond) {
            self.keys.push(key);
            if let Some((_, other)) = &expr.else_branch {
                self.visit_expr(other);
            }
        } else {
            syn::visit::visit_expr_if(self, expr);
        }
    }
}

/// Walk the actual command and read guards. In particular desktop reads
/// are not a second copy of the presentation verbs, and the bench is a
/// separate mailbox owner intercepted before the ordinary read dispatch.
#[derive(Default)]
struct Members(serde_json::Map<String, Value>);

impl Members {
    fn insert(&mut self, key: String) {
        // The corresponding file and function are recorded on the family.
        // Do not copy a function body into a live owner description.
        assert!(self.0.insert(key.clone(), json!({"native":key})).is_none(), "Ambiguous owner guard");
    }
}

impl<'ast> Visit<'ast> for Members {
    fn visit_expr_match(&mut self, expr: &'ast syn::ExprMatch) {
        if matches!(&*expr.expr,Expr::Path(path) if path.path.is_ident("intent")) {
            for arm in &expr.arms {
                if let syn::Pat::TupleStruct(variant)=&arm.pat
                    && variant.path.segments.last().is_some_and(|segment|segment.ident=="Read") {
                    self.visit_expr(&arm.body);
                }
            }
            return;
        }
        if expr.expr.to_token_stream().to_string().replace(' ', "") != "call.member.as_str()" {
            syn::visit::visit_expr_match(self, expr);
            return;
        }
        for arm in &expr.arms {
            let patterns: Vec<_> = match &arm.pat {
                syn::Pat::Or(or) => or.cases.iter().collect(),
                syn::Pat::Wild(_) => continue,
                p => vec![p],
            };
            for p in patterns {
                let key = syn::parse2::<LitStr>(p.to_token_stream()).expect("Classify member guard");
                self.insert(key.value());
            }
        }
    }
    fn visit_expr_binary(&mut self, expr: &'ast syn::ExprBinary) {
        if matches!(expr.left.to_token_stream().to_string().replace(' ', "").as_str(), "call.member" | "c.member")
            && matches!(expr.op, syn::BinOp::Eq(_))
        {
            let key = syn::parse2::<LitStr>(expr.right.to_token_stream()).expect("Classify owner selector");
            self.insert(key.value());
        } else {
            syn::visit::visit_expr_binary(self, expr);
        }
    }
}

fn guards(sources: &mut Sources, routes: &[(&str, &str)]) -> Value {
    let mut members = Members::default();
    let mut paths = Vec::new();
    for &(file, symbol) in routes {
        let f = sources.get(file).iter().find_map(|item| match item {
            Item::Fn(f) if f.sig.ident == symbol => Some(f),
            _ => None,
        }).unwrap_or_else(|| panic!("Missing owner dispatch {file}::{symbol}"));
        let count = members.0.len();
        members.visit_block(&f.block);
        assert!(members.0.len() > count, "Classify dispatch {file}::{symbol}");
        paths.push(format!("{file}::{symbol}"));
    }
    json!({"declaration":paths.join(" + "), "fields":members.0})
}

/// Keep each dispatcher arm separate. Grouped alternatives share the same
/// handler, and a wildcard never proves that a new operation is implemented.
#[derive(Default)]
struct Patterns(BTreeMap<String, ()>);
impl<'a> Visit<'a> for Patterns {
    fn visit_path(&mut self, p: &'a syn::Path) {
        if p.segments.len() == 2 && p.segments[0].ident == "Action" {
            self.0.insert(p.segments[1].ident.to_string(), ());
        }
        syn::visit::visit_path(self, p);
    }
}

#[derive(Default)]
struct Dispatch(BTreeMap<String, Vec<Value>>);
impl<'a> Visit<'a> for Dispatch {
    fn visit_expr_match(&mut self, e: &'a syn::ExprMatch) {
        if matches!(e.expr.as_ref(), Expr::Path(p) if p.path.is_ident("action")) {
            for arm in &e.arms {
                let mut patterns = Patterns::default();
                patterns.visit_pat(&arm.pat);
                let mut methods = Methods::default();
                methods.visit_expr(&arm.body);
                for name in patterns.0.keys() {
                    self.0.entry(name.clone()).or_default().push(json!({
                        "symbol":name, "calls":methods.0.keys().collect::<Vec<_>>(),
                        "guard":arm.guard.is_some(),
                        "handler":"engine/src/actions/dispatch.rs::dispatch_action"
                    }));
                }
            }
        } else {
            syn::visit::visit_expr_match(self, e);
        }
    }
}

#[derive(Default)]
struct Methods(BTreeMap<String, ()>);
impl<'a> Visit<'a> for Methods {
    fn visit_expr_method_call(&mut self, c: &'a syn::ExprMethodCall) {
        if matches!(c.receiver.as_ref(), Expr::Path(p) if p.path.is_ident("self")) {
            self.0.insert(c.method.to_string(), ());
        }
        syn::visit::visit_expr_method_call(self, c);
    }
}

fn main() {
    println!("cargo:rustc-check-cfg=cfg(geist_owner_audit)");
    println!("cargo:rerun-if-env-changed=LINCE_GEIST_AUDIT_DIGEST");
    if let Ok(sha) = env::var("LINCE_GEIST_AUDIT_DIGEST")
        && env::var("GITHUB_ACTIONS").ok().as_deref() == Some("true")
        && env::var("LINCE_GEIST_SOURCE_AUDIT").is_ok()
    {
        assert!(sha.len() == 64 && sha.bytes().all(|b| b.is_ascii_hexdigit()));
        println!("cargo:rustc-cfg=geist_owner_audit");
    }
    let mut sources = Sources::default();
    let mut result = serde_json::Map::new();
    let mut roots = vec![
        ("engine", "engine/src/actions.rs", "Action"),
        (
            "scene-operations",
            "nucleus/src/canvas/scene/operation.rs",
            "Operation",
        ),
        ("canvas-settings", "nucleus/src/canvas.rs", "Setting"),
        ("canvas-components", "nucleus/src/canvas.rs", "Component"),
        (
            "predicates",
            "protein-authority/src/query/predicate.rs",
            "Predicate",
        ),
        ("orders", "protein-authority/src/query/order.rs", "Order"),
        ("organ", "components/src/organ.rs", "OrganOp"),
        ("castle", "components/src/castles.rs", "CastleOp"),
        ("placement", "component-hosts/src/lib.rs", "PlacementEdit"),
        ("transfer-simulation", "component-hosts/src/lib.rs", "TransferSimulationRequest"),
        ("mesh", "world/src/mesh_variants.rs", "Edit"),
        ("imported", "world/src/imported.rs", "Edit"),
        ("desk", "journal/src/model/delegation.rs", "Operation"),
        ("simulation", "simulation/src/worker.rs", "Request"),
        ("simulation-edits", "simulation/src/proposal.rs", "Edit"),
        ("form-ops", "kernel/src/form.rs", "Op"),
        ("form-triggers", "kernel/src/form.rs", "Trigger"),
        ("form-effects", "kernel/src/form.rs", "Effect"),
        ("port-conversions", "kernel/src/ports.rs", "Conversion"),
        ("port-causality", "wire/src/stepping.rs", "Causality"),
        ("aggregates", "protein-authority/src/query/expression.rs", "AggregateOp"),
        ("grouping", "protein-authority/src/query/expression.rs", "GroupBy"),
        ("link-endpoints", "protein-authority/src/query/order.rs", "LinkEndpoint"),
        ("link-directions", "protein-authority/src/query/include.rs", "LinkDirection"),
        ("date-fields", "protein-authority/src/query/predicate.rs", "WorkDateField"),
        ("date-comparisons", "protein-authority/src/query/predicate.rs", "DateComparison"),
        (
            "triggers",
            "karma/src/program/ast/operation.rs",
            "TriggerSource",
        ),
        (
            "inputs",
            "karma/src/program/ast/operation.rs",
            "InputSource",
        ),
        ("expressions", "nucleus/src/geist.rs", "Expr"),
        ("graph-sources", "nucleus/src/geist/graph.rs", "Source"),
        ("graph-channels", "nucleus/src/geist/graph.rs", "Channel"),
        ("state-boundaries", "nucleus/src/geist/installation.rs", "StateBoundary"),
        ("group-selectors", "interface/src/driver/bench_castle/owner/group.rs", "Selector"),
        ("processors", "nucleus/src/geist/graph.rs", "Processor"),
        ("conversions", "nucleus/src/geist/graph.rs", "Conversion"),
        ("lifetimes", "nucleus/src/geist/installation.rs", "Lifetime"),
        ("delivery", "nucleus/src/geist/stream.rs", "Delivery"),
        ("overflow", "nucleus/src/geist/stream.rs", "Overflow"),
        ("media-formats", "nucleus/src/geist/stream.rs", "Format"),
        ("media-pixels", "nucleus/src/geist/stream.rs", "Pixel"),
        ("media-samples", "nucleus/src/geist/stream.rs", "Sample"),
        ("media-progress", "nucleus/src/geist/stream/replies.rs", "Progress"),
        ("owner-modes", "nucleus/src/geist/extension.rs", "Kind"),
        ("media-adapters", "interface/src/geist/media/processor.rs", "Adapter"),
        ("media-instructions", "interface/src/geist/media/processor.rs", "Instruction"),
        ("media-patches", "interface/src/geist/media/processor.rs", "Patch"),
        ("karma-inputs", "nucleus/src/karma/geist.rs", "GeistInput"),
        ("karma-actions", "nucleus/src/karma/geist.rs", "GeistOperation"),
        ("desktop-events", "content/src/behavior.rs", "NativeEvent"),
        ("motions", "laboratory/src/geist/control/scene/motion/action.rs", "Operation"),
        ("experiments", "laboratory/src/geist/scenarios/study.rs", "Study"),
        ("runtimes", "nucleus/src/geist.rs", "Runtime"),
        ("domains", "nucleus/src/geist.rs", "Domain"),
        (
            "protein",
            "protein-authority/src/query/expression.rs",
            "Source",
        ),
        ("canvas", "nucleus/src/canvas.rs", "Request"),
        ("mutation", "nucleus/src/canvas.rs", "Mutation"),
        ("scene", "nucleus/src/canvas/scene/operation.rs", "Request"),
        (
            "karma",
            "karma/src/program/ast/operation.rs",
            "NodeOperation",
        ),
        ("services", "transport/src/protocol.rs", "ClientMessage"),
        ("services.command", "transport/src/command.rs", "Request"),
        ("services.fiote", "fiote/src/config.rs", "Request"),
        ("services.connections", "fiote/src/communication/connection.rs", "Request"),
        ("services.speech", "fiote/src/communication/speech.rs", "Request"),
        ("services.voice", "fiote/src/communication/speech/voice.rs", "Request"),
        ("replies", "transport/src/protocol.rs", "ServerMessage"),
        ("geist", "nucleus/src/geist.rs", "Request"),
        ("document", "workspace/src/scene.rs", "Command"),
        ("workspace", "workspace/src/model.rs", "Op"),
        ("settings", "workspace/src/model.rs", "Setting"),
        ("component", "workspace/src/component.rs", "Command"),
        ("properties", "workspace/src/component.rs", "Property"),
        (
            "presentation",
            "interface/src/geist/presentation.rs",
            "Operation",
        ),
        ("controls", "interface/src/geist/control.rs", "Operation"),
        ("files", "files/src/runs.rs", "FileOp"),
        ("display", "desktop-settings/src/model.rs", "DisplayAction"),
        ("desktop-preferences", "desktop-settings/src/model.rs", "Change"),
        ("desktop-opening", "desktop-settings/src/opening/model.rs", "Ask"),
        ("desktop-mode", "desktop-settings/src/model.rs", "ModeAsk"),
        ("desktop-session", "interface/src/geist/preferences.rs", "Session"),
        ("board-arrangement", "interface/src/canvas_host/kanban/arrange.rs", "Op"),
        ("topology", "interface/src/canvas_host/topology.rs", "Op"),
        ("area-drawing", "workspace/src/areas.rs", "Tool"),
        ("insight","insight/src/actions.rs","InsightAction"),
        ("insight-control","insight/src/actions.rs","Control"),
        ("insight-panel","insight/src/information.rs","Control"),
        ("insight-update","utils/src/self_update.rs","UpdateCommand"),
        ("fiote-voice","fiote-castle/src/session/voice.rs","Operation"),
        ("space-configuration","spaces/src/configuration/model.rs","Request"),
        ("space-map","spaces/src/map.rs","Request"),
        ("space-navigation","spaces/src/map/navigation.rs","Command"),
        ("space-view","spaces/src/map/castle.rs","Task"),
        ("simulation-native","spaces/src/simulation.rs","Operation"),
        ("simulation-command","spaces/src/simulation.rs","Command"),
        ("studio", "interface/src/driver/geist/studio.rs", "Action"),
        ("controller", "interface/src/driver/geist/control.rs", "Edit"),
        ("controller-file", "interface/src/driver/geist/control.rs", "FileAction"),
        ("controller-service", "interface/src/driver/geist/control/remote.rs", "Operation"),
        ("media-request", "media-components/src/lib.rs", "Request"),
        ("sync-request", "sync/src/lib.rs", "Request"),
        ("sync-directory", "sync/src/directory.rs", "Command"),
        ("sync-blob", "sync/src/blobs.rs", "Command"),
        ("sync-offer", "sync/src/offers.rs", "Command"),
        ("sync-plugin", "sync/src/plugins.rs", "Command"),
        ("sync-transfer", "sync/src/transfer.rs", "Command"),
        ("sync-location", "sync/src/location.rs", "Command"),
        ("sync-organ", "sync/src/organ.rs", "Command"),
        ("sync-workspace", "sync/src/workspace.rs", "Command"),
        ("speech", "media-components/src/speech.rs", "Operation"),
        ("video", "media-components/src/video.rs", "Action"),
        ("call", "media-components/src/calls.rs", "Command"),
        ("call-start", "media-components/src/calls.rs", "Intent"),
        ("jobs", "laboratory/src/geist/control/jobs.rs", "Operation"),
        (
            "methods",
            "laboratory/src/geist/control/jobs/methods.rs",
            "Method",
        ),
        ("model", "laboratory/src/geist/control/worker.rs", "Task"),
        (
            "engineering",
            "laboratory/src/geist/engineering/document.rs",
            "Request",
        ),
        (
            "engineering-edits",
            "laboratory/src/geist/engineering/document.rs",
            "Edit",
        ),
        ("ecad-prototype", "ecad/src/prototype/mod.rs", "Command"),
        ("ecad-fork", "ecad/src/catalogue/refresh.rs", "LocalEdit"),
        ("site", "laboratory/src/geist/site/project.rs", "Operation"),
        ("site-edits", "cell/src/geist/lab/sites.rs", "Edit"),
    ];
    let mut nested = BTreeMap::new();
    macro_rules! add {
        ($(($family:literal, $path:literal, $symbol:literal, $ty:ty, $op:literal, $at:literal),)*) => {
            $(
                roots.push((concat!("engine.", $family), $path, $symbol));
                nested.insert(concat!("engine.", $family), ($op, $at));
            )*
        };
    }
    nested_actions!(add);
    for (family, relative, ty) in roots {
        let item = sources
            .get(relative)
            .iter()
            .find_map(|item| match item {
                Item::Enum(def) if def.ident == ty => Some(def),
                _ => None,
            })
            .unwrap_or_else(|| panic!("Missing declaration {relative}::{ty}"));
        let style = match family {
            "desktop-events" | "organ" | "castle" | "mesh" | "imported" | "desk" | "files" | "display"
            | "desktop-preferences" | "desktop-opening" | "desktop-mode"
            | "board-arrangement" | "topology" | "area-drawing" =>
                Some("kebab-case".to_owned()),
            "insight"|"insight-control"|"insight-panel"|"insight-update"=>Some("kebab-case".into()),
            "space-configuration"=>Some("PascalCase".into()),
            "form-ops" | "form-triggers" | "form-effects" | "port-conversions" | "port-causality" =>
                Some("snake_case".to_owned()),
            _ => attribute(&item.attrs, "rename_all"),
        };
        let mut entries = serde_json::Map::new();
        let mut metadata = serde_json::Map::new();
        for v in &item.variants {
            let key = attribute(&v.attrs, "rename")
                .unwrap_or_else(|| name(v.ident.to_string(), style.as_deref()));
            let mut annotations = serde_json::Map::new();
            let fields = v
                .fields
                .iter()
                .enumerate()
                .map(|(index, field)| {
                    let key = attribute(&field.attrs, "rename").unwrap_or_else(|| {
                        field
                            .ident
                            .as_ref()
                            .map_or_else(|| index.to_string(), ToString::to_string)
                    });
                    let ty = field.ty.to_token_stream().to_string();
                    let wire = attribute(&field.attrs, "with");
                    let serde = field.attrs.iter().filter(|attr| attr.path().is_ident("serde"))
                        .map(|attr|attr.to_token_stream().to_string()).collect::<Vec<_>>();
                    annotations.insert(key.clone(), json!({
                        "optional":ty.starts_with("Option <") || serde.iter().any(|attr|attr.contains("default")),
                        "codec":wire, "serde":serde,
                        "custom_schema":field.attrs.iter().any(|attr|attr.path().is_ident("schemars"))
                            || serde.iter().any(|attr|attr.contains("serialize_with"))
                    }));
                    (key, Value::String(ty))
                })
                .collect::<serde_json::Map<_, _>>();
            metadata.insert(key.clone(), json!({"symbol":v.ident.to_string(),"fields":annotations,
                "form":match &v.fields { syn::Fields::Unit=>"unit",syn::Fields::Named(_)=>"named",syn::Fields::Unnamed(_)=>"tuple" }}));
            assert!(
                entries.insert(key, json!(fields)).is_none(),
                "Duplicate member of {family}"
            );
        }
        assert!(!entries.is_empty(), "Empty family {family}");
        let mut row = json!({"declaration":format!("{relative}::{ty}"),"tag":attribute(&item.attrs,"tag"),
            "content":attribute(&item.attrs,"content"),"fields":entries,"metadata":metadata});
        if let Some((operation, path)) = nested.get(family) {
            row["parent"] = json!({"family":"engine","member":operation,"path":path});
            // A pointer alone is ambiguous for nested tagged commands.
            // Record the concrete discriminators at every enclosing level.
            let selectors=match family {
                "engine.trust-claims" => json!({"/request/kind":"claims"}),
                "engine.trust-recipes" => json!({"/request/kind":"claims","/request/request/kind":"recipes"}),
                "engine.trust-remote" => json!({"/request/kind":"remote"}),
                "engine.trust-serving" => json!({"/request/kind":"serving"}),
                "engine.trust-custody" => json!({"/request/kind":"custody"}),
                "engine.receipt-delivery" => json!({"/request/kind":"delivery"}),
                "engine.workspace-record-edit" => json!({"/request/command/operation":"preview",
                    "/request/command/change/operation":"edit_record"}),
                _ => Value::Null,
            };
            if !selectors.is_null() { row["parent"]["selectors"]=selectors; }
        }
        if let Some((member,path)) = match family {
            "services.command" => Some(("command","/request")),
            "services.fiote" => Some(("fiote","/request")),
            "services.connections" => Some(("fiote","/request/Connections/request")),
            "services.speech" => Some(("speech","/request")),
            "services.voice" => Some(("speech","/request/Voice/request")),
            _ => None,
        } {
            row["parent"] = json!({"family":"services","member":member,"path":path});
        }
        assert!(
            result.insert(family.into(), row).is_none(),
            "Duplicate family {family}"
        );
    }
    // Preserve native variants independently of their authored address
    // types. For example item IDs can only enter OrganOp through stable
    // placement UIDs. Never advertise process-local IDs as writable fields.
    for (family, file, adapter) in [
        ("organ", "interface/src/geist/features.rs", "OrganAction"),
        ("castle", "interface/src/geist/features.rs", "CastleAction"),
        ("mesh", "interface/src/geist/features.rs", "MeshAction"),
        ("imported", "interface/src/geist/design/edits.rs", "ImportedAction"),
        ("desk", "interface/src/geist/design/edits.rs", "DeskAction"),
        ("files", "interface/src/geist/files.rs", "Operation"),
        ("display", "interface/src/geist/display.rs", "Operation"),
        ("desktop-preferences", "interface/src/geist/preferences.rs", "Preferences"),
        ("desktop-opening", "interface/src/geist/preferences.rs", "Opening"),
        ("desktop-mode", "interface/src/geist/preferences.rs", "Mode"),
        ("board-arrangement", "interface/src/geist/canvas.rs", "Board"),
        ("topology", "interface/src/geist/canvas.rs", "Topology"),
        ("area-drawing", "interface/src/geist/canvas.rs", "Drawing"),
        ("insight","interface/src/geist/insight.rs","Action"),
        ("insight-control","interface/src/geist/insight.rs","RecordControl"),
        ("insight-panel","interface/src/geist/insight.rs","Panel"),
        ("insight-update","interface/src/geist/insight.rs","Update"),
    ] {
        let ty = sources.get(file).iter().find_map(|i|match i {
            Item::Enum(ty) if ty.ident==adapter => Some(ty),
            _=>None,
        }).unwrap_or_else(||panic!("Missing wire adapter {file}::{adapter}"));
        let row = result.get_mut(family).expect("native operation family");
        row["adapter"] = json!(format!("{file}::{adapter}"));
        row["tag"] = json!(attribute(&ty.attrs,"tag"));
        row["content"] = json!(attribute(&ty.attrs,"content"));
        let style = attribute(&ty.attrs,"rename_all");
        let mut found = BTreeMap::new();
        for operation in &ty.variants {
            let key = attribute(&operation.attrs,"rename")
                .unwrap_or_else(|| name(operation.ident.to_string(),style.as_deref()));
            assert!(found.insert(key.clone(),()).is_none(), "Duplicate adapter member {family}/{key}");
            let original = row["fields"][&key].clone();
            assert!(original.is_object(),"Unclassified adapter member {family}/{key}");
            row["metadata"][&key]["original"] = original;
            row["metadata"][&key]["fields"] = json!({});
            row["metadata"][&key]["form"] = json!(match &operation.fields {
                syn::Fields::Unit=>"unit",syn::Fields::Named(_)=>"named",syn::Fields::Unnamed(_)=>"tuple",
            });
            row["fields"][&key] = json!({});
            for (index,field) in operation.fields.iter().enumerate() {
                let id = attribute(&field.attrs,"rename").unwrap_or_else(||
                    field.ident.as_ref().map_or_else(||index.to_string(),ToString::to_string));
                let rust = field.ty.to_token_stream().to_string();
                row["metadata"][&key]["fields"][&id] = json!({
                    "codec":attribute(&field.attrs,"with"), "optional":rust.starts_with("Option <"),
                    "custom_schema":field.attrs.iter().any(|a|a.path().is_ident("schemars"))});
                row["fields"][&key][&id] = json!(rust);
            }
        }
        assert_eq!(found.len(),row["fields"].as_object().unwrap().len(),"Missing {family} adapter");
    }
    for row in result.values().filter(|v| v["parent"].is_object()) {
        let member = row["parent"]["member"].as_str().expect("Nested operation");
        let parent = row["parent"]["family"].as_str().expect("Nested owner");
        let argument = row["parent"]["path"].as_str()
            .and_then(|path| path.strip_prefix('/'))
            .and_then(|path| path.split('/').next())
            .filter(|field| !field.is_empty()).expect("Nested argument pointer");
        assert!(result[parent]["fields"][member][argument].is_string(),
            "Nested action {parent}/{member} lost its enclosing {argument} argument");
    }
    let mut dispatch = Dispatch::default();
    for item in sources.get("engine/src/actions/dispatch.rs") {
        if let Item::Impl(body) = item {
            for item in &body.items {
                if let syn::ImplItem::Fn(f) = item && f.sig.ident == "dispatch_action" {
                    dispatch.visit_block(&f.block);
                }
            }
        }
    }
    assert!(!dispatch.0.is_empty(), "Missing Action dispatcher");
    for info in result["engine"]["metadata"].as_object_mut().expect("engine metadata").values_mut() {
        let symbol = info["symbol"].as_str().expect("operation symbol");
        let native = dispatch.0.get(symbol).cloned().unwrap_or_default();
        info["dispatch"] = json!(native);
    }
    for (family, relative, method, argument) in [
        (
            "jobs",
            "cell/src/geist/lab/training.rs",
            "training",
            "operation",
        ),
        ("model", "cell/src/geist/lab.rs", "model", "task"),
    ] {
        let mut visitor = Selectors {
            argument,
            keys: Vec::new(),
        };
        for item in sources.get(relative) {
            if let Item::Impl(block) = item {
                for item in &block.items {
                    if let syn::ImplItem::Fn(f) = item
                        && f.sig.ident == method
                    {
                        visitor.visit_block(&f.block);
                    }
                }
            }
        }
        assert!(!visitor.keys.is_empty(), "Classify selectors of {method}");
        let fields = result.get_mut(family).expect("selector family")["fields"]
            .as_object_mut()
            .expect("selector fields");
        for key in visitor.keys {
            let row = json!({"native":format!("{relative}::{method}")});
            assert!(
                fields.insert(key, row).is_none(),
                "Duplicate selector in {family}"
            );
        }
    }
    for (family, relative, ty) in [
        ("shortcuts", "interface/src/commands.rs", "TABLE"),
        ("items", "interface/src/store.rs", "KINDS"),
        ("builders", "interface/src/store.rs", "COMPONENTS"),
        ("studies", "laboratory/src/lib.rs", "METHODS"),
        ("design", "interface/src/geist/design.rs", "MEMBERS"),
        ("media", "interface/src/geist/media.rs", "ACTIONS"),
        ("media-events", "interface/src/geist/media.rs", "EVENTS"),
        ("area-events", "interface/src/geist/area.rs", "EVENTS"),
    ] {
        assert!(
            result
                .insert(family.into(), registry(&mut sources, relative, ty))
                .is_none(),
            "Duplicate family {family}"
        );
    }
    assert!(result.insert("bench".into(), bench(&mut sources)).is_none());
    let simulation_file = "interface/src/geist/design/simulation.rs";
    let mut simulation_reads = registry(&mut sources, simulation_file,"READS");
    let simulation_actions = registry(&mut sources, simulation_file,"ACTIONS");
    let mut expected = result["simulation"]["fields"].as_object().unwrap().keys()
        .map(|member|format!("simulation/{member}")).collect::<Vec<_>>();
    expected.extend(result["simulation-edits"]["fields"].as_object().unwrap().keys()
        .map(|member|format!("simulation/edit/{member}")));
    for name in expected {
        let reader = simulation_reads["fields"].as_object_mut().unwrap().remove(&name).is_some();
        let writer = simulation_actions["fields"].get(&name).is_some();
        assert_ne!(reader,writer,"Missing or ambiguous simulation mode {name}");
    }
    let inputs=sources.get(simulation_file).iter().find_map(|i|match i {
        Item::Enum(ty) if ty.ident=="Input"=>Some(ty),
        _=>None,
    }).expect("Private simulation inputs");
    let record_type=|name:&str|inputs.variants.iter().find(|v|v.ident==name)
        .and_then(|v|v.fields.iter().next()).expect("Simulation record argument")
        .ty.to_token_stream().to_string();
    let reads=simulation_reads["fields"].as_object_mut().unwrap();
    assert_eq!(reads.len(),1,"Classify each private simulation read");
    let entry=reads.get_mut("simulation/proposal").expect("No simulation proposal read");
    let origin=std::mem::replace(entry,json!({"record":record_type("Proposal")}));
    simulation_reads["metadata"]["simulation/proposal"]=json!({"symbol":"Proposal","form":"named",
        "declaration":format!("{simulation_file}::Input"),"registration":origin,
        "fields":{"record":{"optional":false}}});
    let edits=&mut result["simulation-edits"];
    let record=record_type("Edit");
    for name in edits["fields"].as_object().unwrap().keys().cloned().collect::<Vec<_>>() {
        assert!(edits["fields"][&name].get("record").is_none(),"Simulation Edit shadows its record");
        edits["fields"][&name]["record"]=json!(record);
        edits["metadata"][&name]["fields"]["record"]=json!({"optional":false});
    }
    result.insert("simulation-reads".into(), simulation_reads);
    let mut readings=guards(&mut sources, &[
        ("interface/src/geist.rs","handle"),
        ("interface/src/geist/display.rs","handles"),
        ("interface/src/driver/bench_castle/owner.rs","handles"),
        ("interface/src/geist/features.rs","handles"),
    ]);
    // A typed operation that reads has a single source slot. Verify the
    // corresponding live dispatcher explicitly before folding its alias.
    let topology=readings["fields"].as_object_mut().unwrap().remove("topology/read")
        .expect("Register the typed topology read on the placement mailbox");
    assert!(result["topology"]["fields"]["read"].is_object());
    result["topology"]["metadata"]["read"]["registration"]=topology;
    result.insert("desktop-reads".into(),readings);
    result.insert("laboratory-members".into(), guards(&mut sources, &[("cell/src/geist/lab.rs","command")]));
    result.insert("selection".into(), guards(&mut sources, &[("interface/src/geist/workspace.rs", "invoke")]));
    // These call sites use named structures instead of enum variant fields.
    // Read those definitions as well as the outer member guard.
    let starts=result["call-start"]["fields"].as_object().expect("Call intent names")
        .keys().cloned().collect::<Vec<_>>();
    let mut payloads=vec![
        ("media","media/start","interface/src/geist/media/pipeline.rs","Spec"),
        ("media-events","pulse","interface/src/geist/media/acquisition.rs","Pulse"),
        ("bench","bench/target","interface/src/driver/bench_castle/owner/rail.rs","Target"),
        ("desktop-reads","bench/position","interface/src/driver/bench_castle/owner/rail.rs","Position"),
        ("laboratory-members","form","laboratory/src/geist/logic.rs","Program"),
        ("laboratory-members","ports","laboratory/src/geist/logic.rs","Link"),
    ];
    // Each native intent travels in a Start. Its thread, peer and chosen
    // inputs are typed arguments rather than properties of the placement.
    payloads.extend(starts.iter().map(|name|
        ("call-start",name.as_str(),"media-components/src/calls.rs","Start")));
    for (family,key,file,symbol) in payloads {
        let item = sources.get(file).iter().find_map(|i| match i {
            Item::Struct(s) if s.ident==symbol => Some(s),
            _=>None,
        }).unwrap_or_else(||panic!("Missing argument definition {file}::{symbol}"));
        assert!(result[family]["fields"][key].is_object(), "Unlinked payload {family} {key}");
        // This guard has a concrete payload. The source position is
        // retained in metadata, never presented as an argument named "native".
        let origin=std::mem::replace(&mut result[family]["fields"][key],json!({}));
        result[family]["metadata"][key] = json!({"symbol":symbol,"form":"named",
            "declaration":format!("{file}::{symbol}"),"registration":origin,"fields":{}});
        for field in &item.fields {
            let id = attribute(&field.attrs,"rename")
                .unwrap_or_else(||field.ident.as_ref().expect("Named field").to_string());
            let ty=field.ty.to_token_stream().to_string();
            let accepts_default = symbol=="Spec" || ty.starts_with("Option <")
                || field.attrs.iter().any(|a|a.path().is_ident("serde") && a.to_token_stream().to_string().contains("default"));
            // The manual button is allowed to use defaults. A reviewed
            // Start must explicitly choose inputs, including an empty Join.
            let optional=accepts_default && !(family=="call-start" && id=="inputs");
            result[family]["fields"][key][&id] = json!(ty);
            result[family]["metadata"][key]["fields"][&id] = json!({
                "codec":attribute(&field.attrs,"with"),"optional":optional,"native_default":accepts_default});
        }
    }
    let port = sources.get("wire/src/stepping.rs").iter().find_map(|i|match i {
        Item::Struct(s) if s.ident=="Port"=>Some(s), _=>None,
    }).expect("Wire port declaration");
    let layout = port.fields.iter().map(|field|(
        field.ident.as_ref().expect("Named Port field").to_string(),
        json!(field.ty.to_token_stream().to_string())
    )).collect::<serde_json::Map<_,_>>();
    result["laboratory-members"]["metadata"]["form"]["port"] =
        json!({"declaration":"wire/src/stepping.rs::Port","fields":layout});
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("Cargo OUT_DIR"));
    references::collect(&mut sources,&mut result);
    references::mounted(&mut result);
    scan::write(&result);
    fs::write(
        out.join("geist-handlers.json"),
        serde_json::to_vec(&handlers(&mut sources)).expect("encode handlers"),
    )
    .expect("write handler links");
    let path = out.join("geist-operations.json");
    fs::write(
        path,
        serde_json::to_vec(&result).expect("encode operation inventory"),
    )
    .expect("write operation inventory");
}

fn defines(items: &[Item], name: &str) -> bool {
    items.iter().any(|item| match item {
        Item::Fn(f) => f.sig.ident == name,
        Item::Impl(block) => block
            .items
            .iter()
            .any(|i| matches!(i, syn::ImplItem::Fn(f) if f.sig.ident == name)),
        Item::Mod(m) => m
            .content
            .as_ref()
            .is_some_and(|(_, items)| defines(items, name)),
        _ => false,
    })
}

// Share links across all members of an owner. A missing production handler
// or renamed case must fail generation even when no client is connected.
fn handlers(sources: &mut Sources) -> Value {
    let mut links = json!({});
    for (owner, file, symbols) in [
        ("shared", "engine/src/geist.rs", "geist attach owner"),
        ("engine", "karma/src/program/proof.rs", "prove_program"),
        ("engine", "karma/src/program/proof/operation/sources.rs", "validate_input_source validate_trigger_source"),
        ("engine", "karma/src/program/evaluate.rs", "evaluate_program"),
        ("engine", "karma/src/program/evaluate/node.rs", "evaluate_node boundary_value"),
        ("engine", "engine/src/canvas.rs", "register_canvas canvas_action dispatch"),
        ("engine", "nucleus/src/canvas/validation/requests.rs", "validate"),
        ("engine", "nucleus/src/canvas/state.rs", "handle mutate"),
        ("engine", "nucleus/src/canvas/state/mutation.rs", "apply"),
        ("engine", "interface/src/canvas_host.rs", "action"),
        ("engine", "interface/src/scene_doc/canvas.rs", "dispatch"),
        ("engine", "engine/src/karma_history.rs", "validate_geist_arguments geist_arguments"),
        ("engine", "engine/src/karma_geist.rs", "revalidate_karma_geist"),
        ("engine", "engine/src/karma_geist/delivery.rs", "execute_karma_geist recover_karma_geist"),
        ("engine", "cell/src/geist.rs", "invoke"),
        ("geist", "cell/src/geist/rules.rs", "create_rule link_rule output_signal"),
        ("desktop", "interface/src/store.rs", "declare_in declare_base forget"),
        ("geist", "cell/src/geist.rs", "request"),
        ("geist", "nucleus/src/geist/stream/replies.rs", "begin receive expire close"),
        ("geist", "nucleus/src/geist/graph.rs", "signature prepare validate apply decode"),
        ("geist", "nucleus/src/geist/installation.rs", "validate_owners"),
        ("geist", "nucleus/src/geist/stream.rs", "layout validate aligned boundary convert"),
        ("geist", "cell/src/geist/graph.rs", "prepare_graph graph exchange_node retire"),
        ("geist", "cell/src/geist/events.rs", "register remove restore_events deliver_gesture validate"),
        ("desktop", "interface/src/geist/events.rs", "read emit gesture names"),
        ("cases", "nucleus/src/geist/graph/precision.rs", "finite_width_and_choice_connections_are_explicit decimal_scale_is_applied_once_after_the_ratio"),
        ("cases", "nucleus/src/geist/catalogue.rs", "desktop_templates_follow_live_placement_capabilities"),
        ("desktop", "interface/src/geist/area.rs", "install read crossing"),
        ("cases", "interface/src/geist/area.rs", "only_committed_crossings_reach_the_current_occupant"),
        ("cases", "cell/tests/geist/declarations.rs", "registered_action_accepts_button_rule_and_model_and_checks_its_units"),
        ("cases", "cell/tests/geist/fiote_turn.rs", "cancelling_a_fiote_turn_withdraws_the_pending_provider_and_ignores_its_late_action"),
        ("cases", "cell/tests/geist/transfer.rs", "a_headless_rule_transfers_a_structured_provider_to_independent_new_owners"),
        ("cases", "cell/tests/geist/room.rs", "local_and_scoped_fiote_run_the_same_saved_welcome_task_and_revision"),
        ("desktop", "interface/src/geist/media.rs", "describe event read invoke"),
        ("desktop", "interface/src/geist/features.rs", "read invoke dispatch change"),
        ("desktop", "interface/src/canvas_host/topology/behavior.rs", "perform"),
        ("design", "interface/src/geist/design/edits.rs", "invoke desk desk_receipt inspect_copy copy_edit"),
        ("design", "interface/src/geist/design/simulation.rs", "dispatch parse signatures"),
        ("design", "simulation/src/worker.rs", "handle"),
        ("design", "simulation/src/proposal.rs", "action"),
        ("laboratory", "laboratory/src/geist/logic.rs", "describe form ports"),
        ("laboratory", "kernel/src/form.rs", "check evaluate"),
        ("laboratory", "kernel/src/ports.rs", "check"),
        ("cases", "cell/src/geist/lab/logic.rs", "kernel_forms_and_connections_work_without_a_mounted_desktop"),
        ("cases", "cell/src/geist/lab/sites/grants.rs",
            "sealed_regions_bind_the_query_head_principal_expiry_and_revocation"),
        ("cases", "cell/src/geist/lab/library/connect.rs",
            "saved_behavior_reuses_training_coordinates_and_bounds_the_decoded_proposal predictor_uses_applied_values_and_refuses_stale_or_missing_event_inputs"),
        ("cases", "laboratory/src/geist/control/project/tests.rs",
            "independent_owner_survives_predictor_replacement_and_rejects_changed_generation"),
        ("cases", "interface/src/geist/coverage_tests.rs", "attached_desktop_reports_only_observed_native_receipts"),
        ("cases", "interface/src/geist/coverage_tests/voice_tests.rs", "private_fiote_tokens_decisions_and_confirmations_deny_even_stale_controls project_grants_and_coding_preferences_stay_local_including_the_open_menu fiote_chat_only_is_a_personal_choice_in_a_narrow_new_thread all_nine_voice_actions_need_a_separate_local_choice_and_review"),
        ("cases", "interface/src/geist/coverage_tests/physical_tests.rs", "physical_credentials_capture_and_external_requests_stay_with_the_operator"),
        ("cases", "interface/src/geist/design/simulation/tests.rs", "private_simulation_offers_worker_and_proposal_operations"),
        ("cases", "interface/src/geist/features.rs", "review_captures_the_local_selection_and_library_entries placement_dispatch_resolves_stable_room_and_anchor_ids"),
        ("cases", "interface/src/canvas_host/topology/behavior.rs", "changing_an_instance_preserves_the_independent_mesh_property"),
        ("cases", "interface/src/geist/design/edits.rs", "desk_rejects_an_edit_outside_delegation imported_copy_edits_leave_the_source_pinned"),
        ("desktop", "interface/src/driver/bench_castle/owner/preview.rs", "check_motion prepare keep browse inspect playback"),
        ("desktop", "interface/src/driver/bench_castle/owner/group.rs", "resolve matches"),
        ("desktop", "interface/src/driver/bench_castle/owner/rail.rs", "attach position target receipt"),
        ("desktop", "nucleus/src/geist/mechanics.rs", "validate"),
        ("cases", "nucleus/src/geist/mechanics.rs", "motion_units_follow_the_mounted_axis_and_refuse_address_and_domain_swaps"),
        ("shared", "cell/src/geist/subscription.rs", "resolve projection"),
        ("laboratory", "laboratory/src/geist/runtime/area/study.rs", "evaluate"),
        ("laboratory", "laboratory/src/geist/runtime/area/lift.rs", "advance_recorded update_scoped ask answer"),
        ("desktop", "interface/src/driver/bench_castle/playback.rs", "bind play pause tick"),
        ("desktop", "laboratory/src/geist/control/scene/motion/action.rs", "validate_cue submit cancel step contact"),
        ("laboratory", "laboratory/src/geist/scenarios/study.rs", "evaluate"),
        ("laboratory", "laboratory/src/geist/scenarios/portable.rs", "resolve bind run score"),
        ("laboratory", "laboratory/src/geist/engineering/process.rs", "extract solve board"),
        ("laboratory", "laboratory/src/geist/control/binding.rs", "propose settle abort_proposal transaction"),
        ("cases", "nucleus/tests/geist_graph.rs",
            "canonical_binding_bytes reject_unbounded_routes carriage_crossings timed_conversions guarded_shared_call"),
        ("cases", "interface/tests/geist_fixtures.rs",
            "pinned_v1_and_v2_inputs_include_refused_layouts_and_hash_failures post_install_control_replays_timed_steps_through_a_new_headless_owner"),
        ("cases", "engine/tests/command_queries.rs",
            "fresh_queries_resume_the_original_event_and_reuse_repeated_references malformed_numeric_output_is_not_zero_and_does_not_replace_a_good_sample manual_retry_reuses_its_result_and_equal_samples_remain_distinct geist_command_uses_stdin_keeps_private_output_out_of_history_and_checks_pins"),
        ("cases", "interface/tests/geist_media.rs",
            "each_audio_edge_runs_one_saved_karma_rule_even_without_a_display"),
        ("cases", "interface/src/geist/media/permission.rs",
            "operator_grant_binds_private_photo_to_fixed_settings"),
        ("cases", "interface/src/geist/media/shared.rs",
            "an_attached_camera_allows_only_one_silent_view"),
        ("design", "interface/src/geist/design/occupied.rs",
            "occupied_args scope_occupied occupied visit keep"),
        ("cases", "interface/src/geist/design/occupied.rs",
            "occupied_review_has_a_separate_authorized_visit"),
        ("cases", "laboratory/tests/learning/externally_fitted.rs",
            "independently_fitted_onnx_matches_workers_decoding_masks_and_offline_reload"),
        ("cases", "laboratory/src/geist/site/project/tests/journey.rs",
            "captured_site_through_a_fresh_occupied_branch_and_authorized_undo"),
        ("cases", "cell/tests/geist_coverage.rs",
            "drives_independent_native_contracts_and_records_exact_owner_receipts dynamic_owner_must_match_its_declaration_and_withdraw_under_live_identity"),
        ("shared", "engine/src/geist/declaration.rs",
            "attach_declared register_declaration withdraw_declaration declaration handle"),
        ("shared", "nucleus/src/geist/extension.rs", "validate reconcile accepts"),
        ("cases", "laboratory/tests/geist.rs",
            "integrated_studies_one_worker_binary sealed_experiment_rejects_wrong_digest_duplicate_fields_and_stale_authority private_applications_roundtrip_without_a_provider visit_from_a_real_child_is_repeatable_after_reopen_and_relaunch gusts_drive_four_candidates_and_a_stopped_clock_fails wind_permission_method_product_and_step_limits_are_independent assembly_keeps_the_actual_layout_and_fails_a_severed_sheet hillside_inventory_and_occupied_room_publish_at_one_generation authored_pair_survives_codec_and_exports_the_exact_controller"),
        ("cases", "laboratory/tests/geist/occupied_visit.rs",
            "occupied_room_reopens_during_the_greeting"),
        ("cases", "laboratory/tests/geist/selection.rs",
            "narrow_a_running_redesign_before_the_worker_delivers_then_cancel_the_replacement"),
        ("cases", "laboratory/tests/geist_control.rs",
            "registered_worker_learns_restarts_exports_and_replays_on_the_same_mapping service_and_local_controllers_share_reversible_per_feature_history"),
        ("cases", "laboratory/src/geist/site/project/tests/extended.rs",
            "authorized_projection_is_bounded_and_continuations_are_bound_to_the_read geometric_profile_and_optional_classes_never_replace_an_observed_identity corrections_preserve_prior_receipts_and_never_consume_a_hold_twice ranker_is_advisory_and_rejects_stale_revisions replan_reuses_only_valid_calculations_and_matches_clean_replay capture_review_binds_a_promoted_tree_through_construction_and_offline_export"),
        ("laboratory", "laboratory/src/geist/site/project/publication/occupied.rs",
            "occupied review_occupied keep load_occupied"),
        ("cases", "laboratory/src/geist/site/project/tests/user_sites.rs",
            "split_merge_and_reconnect_keep_the_selected_override measured_selection_becomes_a_cut_with_a_mask_and_a_bidirectional_audit native_model_weighing_recovery_and_undo_share_one_publication experiment_uses_site_material_and_only_keeps_authorized_commands"),
        ("cases", "laboratory/src/geist/control/train/settle/tests.rs",
            "text_is_payload_only_and_missing_input_is_not_zero settling_checkpoints_preserve_optimizer_and_withhold_the_exam settling_selection_runs_both_routes_and_reloads_on_each_seed"),
        ("cases", "cell/src/geist/event_tests.rs",
            "mounted_event_is_one_decision recover_only_unapplied isolated_provider_sessions"),
        ("cases", "cell/src/geist/subscription.rs",
            "record_subscription_reserves_a_sentinel_and_owns_its_projection"),
        ("cases", "interface/src/driver/bench_castle/owner/group.rs",
            "nested_live_group_deduplicates_rejects_cycles_and_fails_as_a_unit"),
        ("cases", "laboratory/src/geist/runtime/area/study.rs",
            "scoped_member_renewal_retires_only_the_affected_and_ranked_replies reserved_boundary_matches_checked_and_restores_earlier_receiver"),
        ("cases", "laboratory/src/geist/control/binding.rs",
            "shared_boundary_rolls_back_memory_and_yields_to_manual_control shared_force_is_bounded_only_after_all_live_terms_and_withdrawals"),
        ("cases", "laboratory/src/geist/control/scene/tests.rs",
            "three_straight_legs_keep_positive_turn_and_stop_at_rest_across_cycles impulse_at_com_is_once_even_when_the_default_lever_is_offset explicit_feedback_drive_reaches_the_target_without_a_pose_write final_utterance_score_requires_identity_grant_and_deadline two_way_field_books_opposite_bounded_impulse rotated_prismatic_rail_tracks_one_occurrence_and_reports_blocked_travel"),
        (
            "shared",
            "cell/src/geist/owners.rs",
            "describe discover read offer check apply release",
        ),
        (
            "shared",
            "cell/src/geist/decisions.rs",
            "preview invoke review refuse dispatch commit reconcile replay",
        ),
        (
            "shared",
            "cell/src/geist/archive.rs",
            "save history reserve record",
        ),
        (
            "shared",
            "cell/src/geist/activation.rs",
            "arm supervise run_schedule",
        ),
        (
            "engine",
            "engine/src/geist.rs",
            "behavior_permission requires_behavior_review",
        ),
        (
            "engine",
            "engine/src/actions/dispatch.rs",
            "dispatch_action",
        ),
        (
            "engine",
            "cell/src/geist/owners.rs",
            "action observation act",
        ),
        ("protein", "cell/src/geist/owners.rs", "query read"),
        ("services", "engine/src/component_presentation.rs", "with_component_receipt present_component"),
        ("services", "engine/src/lib.rs", "notifications"),
        ("services", "transport/src/protocol/arguments.rs", "frame_arguments"),
        ("services", "fiote/src/communication/requests.rs", "arguments"),
        ("services", "transport/src/session.rs", "handle_protocol"),
        ("services", "transport/src/terminal/commands.rs", "request handle start active"),
        ("engine", "engine/src/commands.rs", "save_command command_definition"),
        ("engine", "engine/src/workspace_sync.rs", "workspace_request workspace_preview_on"),
        ("engine", "engine/src/workspace_sync/edit.rs", "validate stage_workspace_edits"),
        ("engine", "engine/src/trust_analysis/commands.rs", "trust_analysis_command"),
        ("engine", "engine/src/trust_analysis/claims.rs", "profile_claim_command"),
        ("engine", "engine/src/trust_analysis/summaries.rs", "claim_recipe_command"),
        ("engine", "engine/src/trust_analysis/custody.rs", "evidence_custody_command"),
        ("engine", "engine/src/trust_analysis/serving.rs", "evidence_serving_command"),
        ("engine", "engine/src/trust_analysis/remote/commands.rs", "remote_trust_command"),
        ("engine", "engine/src/transfer_receipts/commands.rs", "transfer_receipt_command"),
        ("engine", "engine/src/transfer_receipts/delivery.rs", "receipt_delivery_command"),
        ("geist", "cell/src/geist/composition.rs", "read check apply"),
        (
            "services",
            "cell/src/geist/services.rs",
            "message describe handle open dispatch page",
        ),
        (
            "laboratory",
            "cell/src/geist/lab.rs",
            "describe discover command check apply read model",
        ),
        ("laboratory", "cell/src/geist/lab/sites.rs", "site review"),
        (
            "laboratory",
            "cell/src/geist/lab/training.rs",
            "train training",
        ),
        (
            "laboratory",
            "laboratory/src/geist/study.rs",
            "validate run page",
        ),
        (
            "laboratory",
            "laboratory/src/geist/engineering/document.rs",
            "describe apply evaluate measure",
        ),
        (
            "laboratory",
            "cell/src/geist/lab/library.rs",
            "register page compatibility",
        ),
        (
            "laboratory",
            "cell/src/geist/lab/remote_jobs.rs",
            "remote_block execute",
        ),
        (
            "laboratory",
            "cell/src/geist/remote/client.rs",
            "recover retire",
        ),
        ("shared", "cell/src/geist/coverage/index.rs", "page route"),
        ("shared", "cell/src/geist/lifecycle.rs", "performs result control commit_control"),
        (
            "cases",
            "cell/tests/geist/teaching.rs",
            "correcting_a_declined_action_keeps_the_receipt_and_original_owner studies_can_expose_dimensions_without_delegating_worker_enforcement",
        ),
        (
            "cases",
            "cell/src/geist/activation_rules.rs",
            "a_reviewed_start_owns_bounded_ticks_until_rule_revision_or_stop",
        ),
        (
            "cases",
            "cell/src/geist/remote/client_tests.rs",
            "a_lost_worker_ack_is_inspected_before_the_next_distinct_block a_revoked_episode_drops_the_live_exchange_and_pauses_only_its_instance",
        ),
        (
            "design",
            "interface/src/geist/design.rs",
            "describe discover handle perform read_project verified",
        ),
        ("desktop", "interface/src/geist.rs", "handle route"),
        ("desktop", "interface/src/commands.rs",
            "table program_command stage_command stage_bindings unavailable"),
        (
            "desktop",
            "interface/src/geist/workspace.rs",
            "describe discover resolve read inspect invoke",
        ),
        (
            "desktop",
            "interface/src/geist/control.rs",
            "catalog resolve read invoke",
        ),
        (
            "desktop",
            "interface/src/geist/presentation.rs",
            "list inspect invoke",
        ),
        ("desktop", "interface/src/geist/document.rs", "read invoke"),
        ("desktop", "interface/src/geist/files.rs", "describe discover operation invoke receipt run"),
        ("desktop", "interface/src/driver/geist/owner.rs", "invoke"),
        ("desktop", "interface/src/geist/media_controls.rs", "describe invoke permit consume revoke"),
        ("desktop", "interface/src/geist/sync.rs", "describe invoke prepare release"),
        ("desktop", "interface/src/geist/sync/typed.rs", "parse"),
        ("desktop", "sync/src/lib.rs", "dispatch"),
        ("desktop", "interface/src/sync.rs", "take"),
        ("desktop", "media-components/src/mounted.rs", "route"),
        ("desktop", "media-components/src/calls.rs", "reviewed"),
        ("desktop", "interface/src/geist/display.rs", "describe handles invoke dispatch snapshot requested heads"),
        ("desktop", "interface/src/geist/preferences.rs", "describe argument invoke arrangement session_change read"),
        ("desktop", "interface/src/geist/preferences/changes.rs", "resolve opening checked stamp"),
        ("desktop", "interface/src/geist/preferences/pending.rs", "verify current install"),
        ("desktop", "interface/src/geist/preferences/mode.rs", "invoke"),
        ("desktop", "interface/src/geist/canvas.rs", "invoke draw describe placement"),
        ("desktop","interface/src/geist/insight.rs","invoke describe read run background data_action argument"),
        ("desktop","interface/src/geist/insight/updates.rs","install eligible invoke marker"),
        ("desktop","interface/src/adapter/insight.rs","record_change declared_change prepare perform update_command info"),
        ("desktop","interface/src/insight.rs","hear_restart restart_when_saved"),
        ("desktop","insight/src/information.rs","controls update_controls"),
        ("desktop","interface/src/geist/voice.rs","describe install invoke release"),
        ("desktop","fiote-castle/src/session.rs","builder operator_button"),
        ("desktop", "interface/src/canvas_host/physical/panel.rs", "open"),
        ("desktop","fiote-castle/src/session/voice/permission.rs","install mount reserve selected dispatch release ready name"),
        ("desktop","fiote-castle/src/session/voice.rs","queue_voice end_conversation track"),
        ("desktop","fiote-castle/src/session/assistant.rs","mount pick"),
        ("desktop","interface/src/adapter/fiote.rs","fiote_run"),
        ("desktop","interface/src/adapter/fiote/audio.rs","run"),
        ("desktop","cell/src/information.rs","request_reviewed accept handle"),
        ("desktop","utils/src/self_update.rs","run_checked_watch_loop"),
        ("desktop","store/src/sync_activity.rs","clear_reviewed latest"),
        ("desktop","engine/src/sync_service.rs","set_sync_history_policy"),
        ("desktop","interface/src/geist/spaces.rs","describe invoke mount endpoint parse check dispatch"),
        ("desktop","spaces/src/configuration.rs","request"),
        ("desktop","spaces/src/map.rs","request"),
        ("desktop","spaces/src/map/castle.rs","refresh run"),
        ("desktop","spaces/src/map/navigation.rs","nav_job"),
        ("desktop","interface/src/geist/simulation.rs","describe invoke register retire"),
        ("desktop","spaces/src/simulation/controls.rs","review submit"),
        ("desktop", "interface/src/canvas_host/kanban/arrange.rs", "plan"),
        ("desktop", "interface/src/canvas_host/topology.rs", "edit check_material_selection"),
        ("desktop","interface/src/canvas_host/topology/behavior/canvas.rs","perform read"),
        ("desktop","interface/src/canvas_host/topology/behavior/typed.rs","topology"),
        ("desktop","interface/src/canvas_host/topology/copies.rs","inventory retire checked_targets edit_targets"),
        ("desktop","interface/src/adding.rs","undo_at"),
        ("desktop","journal/src/service.rs","undo_at"),
        ("desktop","interface/src/area_draw.rs","finished"),
        ("desktop","workspace/src/areas.rs","create"),
        ("desktop", "stage/src/stage/input.rs", "output_modes try_output_mode confirmable_mode_trial keep_output_mode revert_output_mode mode_trial_tick"),
        ("desktop", "interface/src/desktop_settings/arrangement.rs", "carry_out perform publish"),
        ("desktop", "stage/src/stage/displays.rs", "test_arrangement try_arrangement keep_arrangement revert_arrangement confirmable_arrangement"),
        ("desktop", "interface/src/adapter/files.rs", "change"),
        ("desktop", "interface/src/adapter/files/operations.rs", "prepare_change reviewed commit"),
        (
            "desktop",
            "interface/src/driver/bench_castle/owner.rs",
            "dispatch resolve perform",
        ),
        (
            "cases",
            "cell/tests/geist.rs",
            "native_query_to_exact_change_is_reviewable_replayable_and_idempotent unrelated_extension_rechecks_target_and_handles_lost_acknowledgement source_slots_reject_substitutions_duplicates_and_incompatible_clients native_index_pages_declared_operations_without_mounting_the_owner graph_motion_and_media_have_independent_versioned_source_rows protein_group_reselects_on_review_and_refuses_caller_supplied_members structured_peer_gets_only_selected_channels_and_replay_is_offline",
        ),
        (
            "cases",
            "cell/tests/geist_karma.rs",
            "saved_rule_carries_exact_input_into_signal_and_second_rule_once conversation_invokes_the_real_owner_but_cannot_rewrite_a_karma_grant",
        ),
        (
            "cases",
            "interface/src/driver/bench_castle/owner.rs",
            "desktop_shares_the_native_candidate_and_rechecks_generation_and_release rail_owner_has_no_placement_fallback_or_stale_drive_authority named_drive_uses_physical_ports_and_release_stops_paused_playback",
        ),
        (
            "cases",
            "laboratory/tests/geist_project.rs",
            "registered_scenario_worker_seals_the_offer_and_its_replay",
        ),
    ] {
        let items = sources.get(file);
        let symbols: Vec<_> = symbols.split_whitespace().collect();
        for symbol in &symbols {
            assert!(
                defines(items, symbol),
                "Missing Geist link {file}::{symbol}"
            );
        }
        links[owner][file] = json!(symbols);
    }
    links
}
