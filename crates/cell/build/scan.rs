//! The acceptance checkout supplies its complete Cargo member list. Walk
//! production syntax before any runtime enumeration, including disabled
//! features and client-specific packages. These are candidate sources,
//! never evidence that every closure has a semantic adapter.
use super::*;
use std::io::{BufWriter, Write};

fn test_only(attrs: &[syn::Attribute]) -> bool {
    attrs.iter().any(|a| a.path().is_ident("test")
        || a.path().is_ident("cfg") && a.meta.to_token_stream().to_string().replace(' ', "") == "cfg(test)")
}

#[derive(Default)]
struct Scan {
    function: String,
    scope: Vec<String>,
    functions: std::collections::BTreeSet<String>,
    candidates: Vec<Value>,
}

impl Scan {
    fn call(&mut self, name: &str, kind: &str) {
        self.candidates.push(json!({
            "kind":kind,"source":self.function,"module":self.scope,"symbol":name,
            "ordinal":self.candidates.len()
        }));
    }
}

impl<'a> Visit<'a> for Scan {
    fn visit_item_fn(&mut self, f: &'a syn::ItemFn) {
        if test_only(&f.attrs) { return; }
        self.functions.insert(f.sig.ident.to_string());
        let prior = std::mem::replace(&mut self.function, f.sig.ident.to_string());
        syn::visit::visit_item_fn(self, f);
        self.function = prior;
    }
    fn visit_impl_item_fn(&mut self, f: &'a syn::ImplItemFn) {
        if test_only(&f.attrs) { return; }
        self.functions.insert(f.sig.ident.to_string());
        let prior = std::mem::replace(&mut self.function, f.sig.ident.to_string());
        syn::visit::visit_impl_item_fn(self, f);
        self.function = prior;
    }
    fn visit_item_mod(&mut self, m: &'a syn::ItemMod) {
        if test_only(&m.attrs) || m.ident == "tests" { return; }
        self.scope.push(m.ident.to_string());
        syn::visit::visit_item_mod(self,m);
        self.scope.pop();
    }
    fn visit_item_impl(&mut self, i: &'a syn::ItemImpl) {
        if test_only(&i.attrs) { return; }
        self.scope.push(i.self_ty.to_token_stream().to_string());
        if let Some((_, path, _)) = &i.trait_
            && path.segments.last().is_some_and(|p| p.ident == "Owner")
        {
            self.call("Owner", "owner");
        }
        syn::visit::visit_item_impl(self,i);
        self.scope.pop();
    }
    fn visit_item_enum(&mut self, item: &'a syn::ItemEnum) {
        if test_only(&item.attrs) || matches!(item.vis, syn::Visibility::Inherited) { return; }
        let symbol = item.ident.to_string();
        let guarded = ["Command","Request","Action","Event","Intent","Operation","Op","Mutation",
            "Control","Trigger","Message","Edit","Setting","Gesture","Reading","Instrument",
            "Domain","Predicate","InputSource","Task","Method","Decision","Processor",
            "Conversion","Instruction","Policy","Selector","Subscription","Port","Effect","Tool"];
        if !guarded.iter().any(|tail| symbol.ends_with(tail)) { return; }
        let entries = item.variants.iter().filter(|v| !test_only(&v.attrs)).map(|v| {
            let fields = v.fields.iter().enumerate().map(|(index, field)| {
                (field.ident.as_ref().map_or_else(||index.to_string(),ToString::to_string),
                    Value::String(field.ty.to_token_stream().to_string()))
            }).collect::<serde_json::Map<_,_>>();
            json!({"symbol":v.ident.to_string(),"fields":fields})
        }).collect::<Vec<_>>();
        self.candidates.push(json!({"kind":"family","symbol":symbol,"module":self.scope,
            "members":entries,"tag":attribute(&item.attrs,"tag")}));
    }
    fn visit_expr_call(&mut self, e: &'a syn::ExprCall) {
        if let Expr::Path(p) = e.func.as_ref() {
            let path = p.path.to_token_stream().to_string().replace(' ', "");
            if path.ends_with("Action::Id") || path.ends_with("Action::Fn")
                || path.ends_with("::button") || path.ends_with("::make_button")
            {
                self.call(&path,"control");
            }
        }
        syn::visit::visit_expr_call(self,e);
    }
    fn visit_expr_method_call(&mut self, e: &'a syn::ExprMethodCall) {
        let method = e.method.to_string();
        match method.as_str() {
            "register_action" | "register_control" | "set_on_click" | "button" | "on_activate" =>
                self.call(&method, "control"),
            "attach" | "attach_declared" if e.receiver.to_token_stream().to_string().contains("behaviors") =>
                self.call(&method, "registration"),
            _=>{}
        }
        syn::visit::visit_expr_method_call(self,e);
    }
}

pub(super) fn write(inventory: &serde_json::Map<String,Value>) {
    println!("cargo:rerun-if-env-changed=LINCE_GEIST_SOURCE_AUDIT");
    let Ok(revision) = env::var("LINCE_GEIST_SOURCE_AUDIT") else { return };
    assert_eq!(env::var("GITHUB_ACTIONS").ok().as_deref(), Some("true"));
    assert_eq!(env::var("GITHUB_SHA").ok().as_deref(), Some(revision.as_str()));
    let root = PathBuf::from("../..").canonicalize().expect("workspace");
    let path = root.join("target/geist-source-plan.json");
    println!("cargo:rerun-if-changed={}",path.display());
    let manifest:Value = serde_json::from_slice(&fs::read(&path).expect("source package list"))
        .expect("source package manifest");
    assert_eq!(manifest["revision"],revision);
    let input = manifest["files"].as_array().expect("source paths");
    let mut output = BufWriter::new(fs::File::create(root.join("target/geist-syntax.jsonl"))
        .expect("source audit output"));
    for path in input {
        let relative = path.as_str().expect("file name");
        let source = root.join("crates").join(relative);
        assert!(source.canonicalize().is_ok_and(|p| p==source));
        println!("cargo:rerun-if-changed={}",source.display());
        let contents = fs::read_to_string(&source).expect("read product file");
        let mut scan = Scan::default();
        let mut error = None;
        if ["enum ", "fn ", "Action::", "button", "attach", "Owner", "register_", "on_click", "on_activate"]
            .iter().any(|needle|contents.contains(*needle))
        {
            match syn::parse_file(&contents) {
                Ok(file) => scan.visit_file(&file),
                Err(e) => error = Some(e.to_string()),
            }
        }
        for entry in &mut scan.candidates {
            let symbol = entry["symbol"].as_str().expect("candidate symbol");
            let declaration = format!("{relative}::{symbol}");
            let families = inventory.iter().filter(|(_,item)|item["declaration"]==declaration || item["adapter"]==declaration)
                .map(|(name,_)|name).collect::<Vec<_>>();
            entry["mapped"] = json!(families);
        }
        let row = json!({"file":relative, "revision":revision, "error":error,
            "functions":scan.functions,"candidates":scan.candidates});
        serde_json::to_writer(&mut output,&row).expect("write source audit");
        writeln!(output).expect("finish source row");
    }
    output.flush().expect("finish source audit");
}
