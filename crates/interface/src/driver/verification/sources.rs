//! Test-only source discovery. A comment, string, macro body, helper function
//! or similarly named test in another file is not evidence of a test here.
use super::{Record, Test};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Component, Path},
};

fn collect(items: &[syn::Item], names: &mut BTreeSet<String>) {
    for item in items {
        match item {
            syn::Item::Mod(module) => {
                if let Some((_, inner)) = &module.content {
                    collect(inner, names);
                }
            }
            syn::Item::Fn(f)
                if f.sig.inputs.is_empty()
                    && f.attrs.iter().any(|a| {
                        let path = a.path();
                        path.is_ident("test")
                            || (path.segments.len() == 2
                                && (path.segments[0].ident == "tokio"
                                    || path.segments[0].ident == "async_std")
                                && path.segments[1].ident == "test")
                    }) =>
            {
                names.insert(f.sig.ident.to_string());
            }
            _ => {}
        }
    }
}

fn declarations(source: &str) -> Result<BTreeSet<String>, syn::Error> {
    let mut names = BTreeSet::new();
    collect(&syn::parse_file(source)?.items, &mut names);
    Ok(names)
}

pub(super) fn source_file(root: &Path, file: &str) -> bool {
    let path = Path::new(file);
    path.starts_with("crates")
        && path.components().all(|c| matches!(c, Component::Normal(_)))
        && path.extension().is_some_and(|ext| ext == "rs")
        && root.join(path).is_file()
}

pub(super) fn index(
    root: &Path,
    record: &Record,
) -> Result<BTreeMap<String, BTreeSet<String>>, String> {
    let mut files = BTreeMap::new();
    for claim in record.items.iter().flat_map(|e| &e.claims) {
        let Test::Rust { file, .. } = &claim.test else {
            continue;
        };
        if files.contains_key(file) || !source_file(root, file) {
            continue;
        }
        let source =
            std::fs::read_to_string(root.join(file)).map_err(|e| format!("{file} · {e}"))?;
        let names = declarations(&source).map_err(|e| format!("{file} · {e}"))?;
        files.insert(file.clone(), names);
    }
    Ok(files)
}

#[test]
fn only_attributed_test_functions_count() {
    let source = r##"
        // #[test] fn in_comment() {}
        static SOURCE: &str = "#[test] fn in_string() {}";
        fn helper() {}
        #[test] fn arguments(n: u8) {}
        #[cfg(test)]
        mod tests {
            #[test]
            #[ignore = "separate provider"]
            fn installed() {}
            #[tokio::test(flavor = "current_thread")]
            async fn checked() {}
        }
    "##;
    assert_eq!(
        declarations(source).unwrap(),
        BTreeSet::from(["installed".into(), "checked".into()])
    );
}
