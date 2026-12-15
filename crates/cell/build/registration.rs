//! Resolve native registry IDs from constants without linking desktop-only
//! packages into the Cell. An unsupported expression keeps its source symbol
//! and is marked as needing a live, independently enumerated native value.
use super::*;

fn module(root: &str, here: &str, path: &syn::Path) -> Option<(String,String)> {
    let mut parts = path.segments.iter().map(|p| p.ident.to_string()).collect::<Vec<_>>();
    let constant = parts.pop()?;
    if parts.is_empty() { return Some((here.into(),constant)); }
    let mut folder = if parts[0] == "crate" {
        parts.remove(0);
        PathBuf::from(root)
    } else {
        let mut folder = PathBuf::from(here);
        if folder.file_name().is_some_and(|s| s=="mod.rs" || s=="lib.rs") { folder.pop(); }
        else { folder.set_extension(""); }
        while parts.first().is_some_and(|p| p=="self" || p=="super") {
            if parts.remove(0)=="super" { folder.pop(); }
        }
        folder
    };
    folder.extend(parts);
    if !folder.starts_with(root) { return None; }
    for file in [folder.with_extension("rs"),folder.join("mod.rs")] {
        if PathBuf::from("..").join(&file).is_file() {
            return Some((file.to_str()?.into(),constant));
        }
    }
    None
}

fn field<'a>(e:&'a syn::ExprStruct, key:&str)->Option<&'a Expr> {
    e.fields.iter().find_map(|f|match &f.member {
        syn::Member::Named(name) if name==key => Some(&f.expr),
        _ => None,
    }).or(e.rest.as_deref())
}

fn visit(sources:&mut Sources, here:&str, expr:&Expr, projection:&[String], depth:usize) -> Option<String> {
    if depth > 16 { return None; }
    match expr {
        Expr::Lit(syn::ExprLit{lit:syn::Lit::Str(value),..}) => Some(value.value()),
        Expr::Reference(r) => visit(sources,here,&r.expr,projection,depth+1),
        Expr::Struct(e) => {
            let (key, tail) = projection.split_first()?;
            let inner = field(e,key)?;
            let rest = if e.rest.as_deref().is_some_and(|s| std::ptr::eq(s,inner)) { projection } else { tail };
            visit(sources,here,inner,rest,depth+1)
        }
        Expr::Index(i) => {
            let mut keys = vec![i.index.to_token_stream().to_string()];
            keys.extend_from_slice(projection);
            visit(sources,here,&i.expr,&keys,depth+1)
        }
        Expr::Field(f) => {
            let mut keys = vec![f.member.to_token_stream().to_string()];
            keys.extend_from_slice(projection);
            visit(sources,here,&f.base,&keys,depth+1)
        }
        Expr::Array(a) => {
            let (index,tail)=projection.split_first()?;
            visit(sources,here,a.elems.iter().nth(index.parse::<usize>().ok()?)?,tail,depth+1)
        }
        Expr::Path(p) => {
            let base = here.split_once("/src/")?.0;
            let (file,key) = module(&format!("{base}/src"), here,&p.path)?;
            let body = sources.get(&file).iter().find_map(|item| match item {
                Item::Const(def) if def.ident==key.as_str() => Some(def.expr.clone()),
                _=>None,
            })?;
            visit(sources,&file,&body,projection,depth+1)
        }
        _=>None
    }
}

pub(super) fn identity(sources:&mut Sources, here:&str, symbol:&str, expr:&Expr) -> (String, Option<String>) {
    let name = match symbol {
        "KINDS"=>"kind", "COMPONENTS"=>"seeded", "METHODS"=>"name",
        _=>panic!("Unclassified registry {symbol}"),
    };
    let declaration = match expr {
        Expr::Struct(e) => field(e,name).unwrap_or(expr),
        _=>expr,
    };
    let source = declaration.to_token_stream().to_string().replace(' ', "");
    let resolved = visit(sources,here,expr,&[name.to_string()],0);
    (source,resolved)
}
