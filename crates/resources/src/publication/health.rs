//! A Medicine import usually follows the whole course (many lessons import
//! their parent, which imports every sibling). Let Sources select smaller
//! modules without altering the authored graph or silently losing links.
use super::*;
use lingua::grammar::grammar::{self as ast, Declaration};

const MEDICINE: &str = "r_6DTDCDP6JQ2AV7S78QPGKM2V65";
const SHOULDER: &str = "r_3FMFP89VW6PWQDNK5ZHP0WX1AG";
const MODULES: &[(&str, &str)] = &[
    ("foundations/", "Foundations"),
    ("musculoskeletal/", "Musculoskeletal system"),
    ("orthopedics/shoulder/", "Shoulder"),
    ("orthopedics/", "Orthopedics including Shoulder"),
    (
        "medical-and-clinical-sciences/",
        "Medical and clinical sciences",
    ),
    (
        "public-health-and-epidemiology/",
        "Public health and epidemiology",
    ),
    (
        "pharmacology-and-toxicology/",
        "Pharmacology and toxicology",
    ),
];

fn defines(doc: &Document, uid: &str) -> bool {
    doc.project.records.iter().any(|record| record.uid == uid)
}

/// Restrict *ingestion*, after the existing loader has resolved the original
/// documents and checked their hashes. An empty selection keeps the full import.
pub(super) fn select(
    documents: &mut Vec<Document>,
    options: &mut Vec<Dependency>,
    selected: &[String],
) -> Result<()> {
    let entry = &documents[0];
    if !(defines(entry, MEDICINE) || defines(entry, SHOULDER)) {
        return Ok(());
    }
    let Some(index) = documents.iter().find(|doc| defines(doc, MEDICINE)) else {
        return Ok(());
    };
    let mut folders = Vec::new();
    for &(folder, label) in MODULES {
        let uri = resolve(&index.base, folder)?;
        if documents.iter().any(|doc| doc.base.starts_with(&uri)) {
            if selected.contains(&uri) {
                folders.push(uri.clone());
            }
            options.push(Dependency {
                uri,
                label: format!("Health · {label}"),
                required: false,
            });
        }
    }
    if folders.is_empty() {
        return Ok(());
    }
    let sources = resolve(&index.base, "sources/")?;
    let mut keep = BTreeSet::from([entry.base.clone(), index.base.clone()]);
    for doc in documents.iter() {
        if folders.iter().any(|folder| doc.base.starts_with(folder)) {
            keep.insert(doc.base.clone());
            for import in &doc.project.imports {
                let target = resolve(&doc.base, &import.target)?;
                if target.starts_with(&sources) {
                    keep.insert(target);
                }
            }
        }
    }
    // Cross-module references remain ordinary address links. They can be
    // followed later without importing the target Record now.
    let mut links = BTreeMap::new();
    for doc in documents.iter().filter(|doc| !keep.contains(&doc.base)) {
        for record in &doc.project.records {
            if let Some(slug) = &record.slug {
                links.insert(slug.clone(), format!("{}#{}", doc.base, record.uid));
            }
        }
    }
    documents.retain(|doc| keep.contains(&doc.base));
    let first = documents[0].base.clone();
    for doc in documents {
        let mut parsed = lingua::parse(&doc.text).map_err(|error| error.to_string())?;
        parsed
            .declarations
            .retain(|item| !matches!(item, Declaration::Import(_)));
        for item in &mut parsed.declarations {
            if let Declaration::Record(record) = item {
                for field in &mut record.header.rest {
                    if let ast::RecordField::Assertion(assertion) = &mut field.field
                        && let Some(ast::AssertionTail::Link(link)) = &mut assertion.tail
                        && !link.target.is_uri()
                        && let Some(uri) = links.get(link.target.value())
                    {
                        link.target = ast::Reference::uri(uri.clone());
                    }
                }
            }
        }
        // Reopening an exported module from any of its documents must load
        // the same selection. A star avoids a quadratic number of edges.
        let mut declarations = Vec::new();
        for uri in &keep {
            if uri != &doc.base && (doc.base == first || uri == &first) {
                declarations.push(Declaration::Import(ast::Import {
                    target: ast::ImportTarget::uri(uri.clone()),
                    locations: None,
                }));
            }
        }
        declarations.extend(parsed.declarations);
        parsed.declarations = declarations;
        doc.text = lingua::format(&parsed);
        // Variant hashes prevent an existing partial import being treated as
        // identical when the user subsequently requests the full course.
        doc.hash = fingerprint(doc.text.as_bytes());
        doc.project.imports = lingua::project(&parsed).map_err(|e| e.to_string())?.imports;
        for record in &mut doc.project.records {
            for assertion in &mut record.assertions {
                if let Some(slug) = &assertion.object_slug
                    && let Some(uri) = links.get(slug)
                {
                    assertion.object_slug = None;
                    assertion.object_uid = None;
                    assertion.object_uri = Some(uri.clone());
                }
            }
        }
    }
    Ok(())
}
