//! Inventory the production declarations at build time. This is deliberately
//! independent of the installed runtime owners, their grants and their UI.
use quote::ToTokens;
use serde_json::{Value, json};
use std::{collections::BTreeMap, env, fs, path::PathBuf};
use syn::{Expr, Item, LitStr, Meta, Token, punctuated::Punctuated, visit::Visit};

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
    let mut entries = serde_json::Map::new();
    for (slot, entry) in array.elems.iter().enumerate() {
        let (key, source) = if symbol == "TABLE" {
            let syn::Expr::Tuple(row) = entry else {
                panic!("Expected a command declaration")
            };
            let id = syn::parse2::<LitStr>(row.elems[0].to_token_stream())
                .expect("Static command id")
                .value();
            (id, row.elems[2].to_token_stream().to_string())
        } else if symbol == "MEMBERS" {
            let id = syn::parse2::<LitStr>(entry.to_token_stream())
                .expect("Static design operation")
                .value();
            (id.clone(), id)
        } else {
            let source = entry.to_token_stream().to_string();
            (source.clone(), source)
        };
        assert!(
            entries
                .insert(key, json!({"native":source,"slot":slot}))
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

fn main() {
    let mut sources = Sources::default();
    let mut result = serde_json::Map::new();
    let roots = [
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
        ("mobile/app", "mobile/src/app.rs", "Intent"),
        ("mobile/knowledge", "mobile/src/knowledge.rs", "Intent"),
        ("mobile/map", "mobile/src/map.rs", "Intent"),
        ("mobile/workflows", "mobile/src/workflows.rs", "Intent"),
        ("mobile/transport", "mobile/src/transport.rs", "Intent"),
        ("mobile/geist", "mobile/src/geist/editor.rs", "Editor"),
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
        ("site", "laboratory/src/geist/site/project.rs", "Operation"),
        ("site-edits", "cell/src/geist/lab/sites.rs", "Edit"),
    ];
    for (family, relative, ty) in roots {
        let item = sources
            .get(relative)
            .iter()
            .find_map(|item| match item {
                Item::Enum(def) if def.ident == ty => Some(def),
                _ => None,
            })
            .unwrap_or_else(|| panic!("Missing declaration {relative}::{ty}"));
        let style = attribute(&item.attrs, "rename_all");
        let mut entries = serde_json::Map::new();
        for v in &item.variants {
            let key = attribute(&v.attrs, "rename")
                .unwrap_or_else(|| name(v.ident.to_string(), style.as_deref()));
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
                    (key, Value::String(field.ty.to_token_stream().to_string()))
                })
                .collect::<serde_json::Map<_, _>>();
            assert!(
                entries.insert(key, json!(fields)).is_none(),
                "Duplicate member of {family}"
            );
        }
        assert!(!entries.is_empty(), "Empty family {family}");
        let row = json!({"declaration":format!("{relative}::{ty}"),"tag":attribute(&item.attrs,"tag"),"fields":entries});
        assert!(
            result.insert(family.into(), row).is_none(),
            "Duplicate family {family}"
        );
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
    ] {
        assert!(
            result
                .insert(family.into(), registry(&mut sources, relative, ty))
                .is_none(),
            "Duplicate family {family}"
        );
    }
    assert!(result.insert("bench".into(), bench(&mut sources)).is_none());
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("Cargo OUT_DIR"));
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
        ("shared", "cell/src/geist/lifecycle.rs", "performs result"),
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
        (
            "mobile",
            "mobile/src/geist/surface.rs",
            "discover resolve read prepare commit release",
        ),
        ("desktop", "interface/src/geist.rs", "handle route"),
        (
            "desktop",
            "interface/src/geist/workspace.rs",
            "describe discover resolve read invoke",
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
        (
            "desktop",
            "interface/src/driver/bench_castle/owner.rs",
            "dispatch resolve perform",
        ),
        (
            "cases",
            "cell/tests/geist.rs",
            "native_query_to_exact_change_is_reviewable_replayable_and_idempotent unrelated_extension_rechecks_target_and_handles_lost_acknowledgement source_slots_reject_substitutions_duplicates_and_incompatible_clients native_index_pages_declared_operations_without_mounting_the_owner",
        ),
        (
            "cases",
            "cell/tests/geist_karma.rs",
            "saved_rule_carries_exact_input_into_signal_and_second_rule_once conversation_invokes_the_real_owner_but_cannot_rewrite_a_karma_grant",
        ),
        (
            "cases",
            "interface/src/driver/bench_castle/owner.rs",
            "desktop_shares_the_native_candidate_and_rechecks_generation_and_release",
        ),
        (
            "cases",
            "mobile/src/geist/tests.rs",
            "native_button_rechecks_input_priority_and_replays_only_the_original_ticket secret_and_underlying_controls_are_hidden_and_release_honors_edits",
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
