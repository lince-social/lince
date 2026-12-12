//! Inventory the production declarations at build time. This is deliberately
//! independent of the installed runtime owners, their grants and their UI.
use quote::ToTokens;
use serde_json::{Value, json};
use std::{env, fs, path::PathBuf};
use syn::{Item, LitStr, Meta, Token, punctuated::Punctuated};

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
fn registry(relative: &str, symbol: &str) -> Value {
    let path = PathBuf::from("..").join(relative);
    println!("cargo:rerun-if-changed={}", path.display());
    let source = fs::read_to_string(&path).expect("read registration table");
    let item = syn::parse_file(&source)
        .expect("parse registration table")
        .items
        .into_iter()
        .find_map(|item| match item {
            Item::Const(c) if c.ident == symbol => Some(c),
            _ => None,
        })
        .unwrap_or_else(|| panic!("Missing {relative}::{symbol}"));
    let expr = match *item.expr {
        syn::Expr::Reference(r) => *r.expr,
        other => other,
    };
    let syn::Expr::Array(array) = expr else {
        panic!("Supply registration adapter for {relative}::{symbol}")
    };
    let mut entries = serde_json::Map::new();
    for entry in array.elems {
        let (key, source) = if symbol == "TABLE" {
            let syn::Expr::Tuple(row) = entry else {
                panic!("Expected a command declaration")
            };
            let id = syn::parse2::<LitStr>(row.elems[0].to_token_stream())
                .expect("Static command id")
                .value();
            (id, row.elems[2].to_token_stream().to_string())
        } else {
            let source = entry.to_token_stream().to_string();
            (source.clone(), source)
        };
        assert!(
            entries.insert(key, json!({"native":source})).is_none(),
            "Duplicate {relative}::{symbol} entry"
        );
    }
    assert!(!entries.is_empty());
    json!({"declaration":format!("{relative}::{symbol}"),"fields":entries,"registry":true})
}

fn main() {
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
        ("jobs", "laboratory/src/geist/control/jobs.rs", "Operation"),
        (
            "methods",
            "laboratory/src/geist/control/jobs/methods.rs",
            "Method",
        ),
        ("model", "laboratory/src/geist/control/worker.rs", "Task"),
        ("site", "laboratory/src/geist/site/project.rs", "Operation"),
    ];
    for (family, relative, ty) in roots {
        let path = PathBuf::from("..").join(relative);
        println!("cargo:rerun-if-changed={}", path.display());
        let source = fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("Cannot inventory {relative}: {e}"));
        let item = syn::parse_file(&source)
            .unwrap_or_else(|e| panic!("{relative}: {e}"))
            .items
            .into_iter()
            .find_map(|item| match item {
                Item::Enum(def) if def.ident == ty => Some(def),
                _ => None,
            })
            .unwrap_or_else(|| panic!("Missing declaration {relative}::{ty}"));
        let style = attribute(&item.attrs, "rename_all");
        let mut entries = serde_json::Map::new();
        for v in item.variants {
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
        result.insert(family.into(),json!({"declaration":format!("{relative}::{ty}"),"tag":attribute(&item.attrs,"tag"),"fields":entries}));
    }
    for (family, relative, ty) in [
        ("shortcuts", "interface/src/commands.rs", "TABLE"),
        ("items", "interface/src/store.rs", "KINDS"),
        ("builders", "interface/src/store.rs", "COMPONENTS"),
        ("studies", "laboratory/src/lib.rs", "METHODS"),
    ] {
        result.insert(family.into(), registry(relative, ty));
    }
    let path =
        PathBuf::from(env::var_os("OUT_DIR").expect("Cargo OUT_DIR")).join("geist-operations.json");
    fs::write(
        path,
        serde_json::to_vec(&result).expect("encode operation inventory"),
    )
    .expect("write operation inventory");
}
