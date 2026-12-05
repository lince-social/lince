use crate::{
    offline_package::OneStore,
    place_form::Form,
    place_package_io::{catalogue, write_new},
};
use lince_world::package::{
    manifest::Purpose,
    open::{Gate, open},
    pack::Pack,
    visitor::publish,
};
use std::path::Path;
const FORM: Form = Form {
    fields: &[
        ("Host-authorized source workspace package", ""),
        ("New visitor workspace package", ""),
        ("Finest level", "1"),
        ("Purposes (draw, collide)", "draw,collide"),
    ],
    actions: &["Publish public visitor copy", "Reopen visitor copy offline"],
    apply,
};
fn apply(action: &str, v: &[String]) -> Result<(Vec<String>, String), String> {
    let to = Path::new(&v[1]);
    if action == "Reopen visitor copy offline" {
        let p = Pack::open(to).map_err(|e| e.to_string())?;
        let r = open(&p, &Gate::offline(), &OneStore).map_err(|e| e.to_string())?;
        if !r.usable() {
            return Err(r
                .missing
                .iter()
                .map(|m| m.line())
                .collect::<Vec<_>>()
                .join("\n"));
        }
        return Ok((
            v.to_vec(),
            format!(
                "Visitor package reopened entirely offline. {} documents, {} payloads, {} network requests, {} optional gaps.",
                r.documents.len(),
                r.payloads.len(),
                r.sent,
                r.missing.len()
            ),
        ));
    }
    let (cat, p) = catalogue(Path::new(&v[0]))?;
    let level: u8 = v[2].parse().map_err(|_| "Invalid level")?;
    if level > p.max_level {
        return Err("Level exceeds source package coverage".into());
    }
    let mut purposes = Vec::new();
    for name in v[3].split(',') {
        let purpose = match name.trim() {
            "draw" => Purpose::Draw,
            "collide" => Purpose::Collide,
            _ => return Err("Unknown purpose".into()),
        };
        if !p.purposes.contains(&purpose) {
            return Err("Source does not carry this purpose".into());
        }
        if !purposes.contains(&purpose) {
            purposes.push(purpose)
        }
    }
    let result = publish(&cat, p.scene, level, purposes, &OneStore)?;
    write_new(to, &result)?;
    Ok((
        v.to_vec(),
        format!(
            "Published {} verified public blobs, {} encoded bytes. Required payloads {}, optional {}.",
            result.report.blobs,
            result.report.bytes,
            result.report.required_payloads,
            result.report.optional_payloads
        ),
    ))
}
#[cfg(test)]
mod tests {
    use super::*;
    use lince_world::package::{Rights, fixture::supplied, pack};
    #[test]
    fn scope_filters_before_serialization() {
        let mut f = supplied();
        f.catalogue.documents.get_mut(&f.scene).unwrap().rights = Rights::Public;
        let private = f.catalogue.documents[&f.notes].name.clone();
        let jig = f.catalogue.documents[&f.scene].document.definitions[&f.jig].part;
        // The bracket and screw surfaces the scene needs are only shared: a public copy is refused.
        assert_eq!(
            publish(&f.catalogue, f.scene, 1, vec![Purpose::Draw], &OneStore).unwrap_err(),
            "A mandatory payload is unavailable to the public visitor"
        );
        // The host authorizes the place's mandatory payloads; the private jig's stay private.
        for p in &mut f.catalogue.payloads {
            if p.required {
                p.rights = Rights::Public;
            }
        }
        let out = publish(&f.catalogue, f.scene, 1, vec![Purpose::Draw], &OneStore).unwrap();
        let p = Pack::from_bytes(pack::encode(&out.root, &out.blobs).unwrap()).unwrap();
        let r = open(&p, &Gate::offline(), &OneStore).unwrap();
        assert!(r.usable());
        assert_eq!(r.sent, 0);
        assert!(
            !r.scene()
                .unwrap()
                .definitions
                .values()
                .any(|d| d.part == jig)
        );
        assert!(r.documents.iter().all(|d| d.name != private));
    }
}

crate::place_form::declare_form!(
    "visitor_copy",
    "Publish a public place copy",
    "Project an authorized local workspace package into a public visitor profile and reopen it offline."
);
