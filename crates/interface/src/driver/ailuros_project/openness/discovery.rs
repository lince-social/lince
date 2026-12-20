use super::super::studies::records;
use super::*;
use lince_ailuros_project::dependencies::discovery::{Candidate, Catalog};
use std::cell::RefCell;

#[derive(Clone, Copy)]
pub(super) struct Fields {
    pub id: NodeIdx,
    pub kind: NodeIdx,
    pub terms: NodeIdx,
    pub redistribution: NodeIdx,
    pub version: NodeIdx,
    pub affects: NodeIdx,
    pub alternative: NodeIdx,
    pub source: NodeIdx,
    pub payload: NodeIdx,
    pub digest: NodeIdx,
}
impl Fields {
    fn fill(self, w: &mut World, c: &Candidate, prior: Option<&Item>) {
        let item = prior.filter(|i| c.matches(i)).unwrap_or(&c.item);
        for (node, text) in [
            (self.id, item.id.as_str()),
            (self.kind, item.kind.as_str()),
            (self.terms, item.license.as_str()),
            (self.redistribution, item.redistribution.as_str()),
            (self.version, item.revision.as_str()),
            (self.source, item.source.as_str()),
            (self.alternative, item.alternative.as_deref().unwrap_or("")),
            (self.payload, ""),
            (self.digest, item.sha256.as_deref().unwrap_or("")),
        ] {
            w.set_field_text(node, text)
        }
        w.set_field_text(self.affects, &item.affects.join("; "));
    }
    /// Preserve the selected item and digest even for members embedded in a closure.
    fn reviewed(self, w: &mut World, c: &Candidate) -> Result<Item, String> {
        let [
            id,
            kind,
            terms,
            redistribution,
            version,
            affects,
            alternative,
            source,
            payload,
            digest,
        ] = records::values(
            w,
            [
                self.id,
                self.kind,
                self.terms,
                self.redistribution,
                self.version,
                self.affects,
                self.alternative,
                self.source,
                self.payload,
                self.digest,
            ],
        );
        let mut item = declared(
            &id,
            &terms,
            &redistribution,
            &version,
            &affects,
            &alternative,
            &source,
        )?;
        item.kind = kind;
        item.origin = c.item.origin.clone();
        item.sha256 = c.item.sha256.clone();
        item.included = c.item.included;
        item.digest_scope = c.item.digest_scope.clone();
        if !payload.is_empty()
            || item.sha256.as_deref().unwrap_or("") != digest
            || !c.matches(&item)
        {
            return Err(
                "The candidate or its inputs changed. Load it again before declaring.".into(),
            );
        }
        Ok(item)
    }
}

fn select<'a>(scan: &'a Catalog, name: &str) -> Result<&'a Candidate, String> {
    let c = if let Ok(n) = name.trim_start_matches('#').parse::<usize>() {
        n.checked_sub(1)
            .and_then(|i| scan.candidates.values().nth(i))
    } else {
        scan.candidates.get(name)
    };
    c.ok_or_else(|| "Choose the displayed number or ID of a dependency candidate.".into())
}
fn page(scan: &Catalog, page: usize, chosen: &str) -> String {
    let mut out = vec![format!(
        "{} candidates · {} uncovered · {} changed · {} unresolved including indirect requirements · {} missing inputs or reports",
        scan.candidates.len(),
        scan.uncovered.len(),
        scan.changed.len(),
        scan.unresolved.len(),
        scan.gaps.len()
    )];
    let from = page.saturating_sub(1).saturating_mul(10);
    out.extend(scan.gaps.iter().skip(from).take(10).cloned());
    for (i, (id, c)) in scan.candidates.iter().enumerate().skip(from).take(10) {
        out.push(format!(
            "#{} · {} · {} · {}",
            i + 1,
            scan.status(id),
            id,
            c.label
        ))
    }
    if let Ok(c) = select(scan, chosen) {
        let names = |set: &BTreeSet<String>| set.iter().cloned().collect::<Vec<_>>().join(", ");
        out.push(format!(
            "{} · {} · {}\nInputs · {}\nAffects · {}",
            c.item.id,
            c.label,
            c.item.revision,
            names(&c.paths),
            c.item.affects.join(", ")
        ));
        if let Some(hint) = &c.hint {
            out.push(format!(
                "Detected terms for review · {}",
                hint.chars().take(256).collect::<String>()
            ))
        }
        if !c.features.is_empty() {
            out.push(format!("Enabled features · {}", names(&c.features)))
        }
        if !c.requires.is_empty() {
            out.push(format!("Requires · {}", names(&c.requires)));
            let pending = c.requires.intersection(&scan.unresolved).cloned().collect();
            out.push(format!("Unresolved requirements · {}", names(&pending)));
        }
    }
    out.join("\n")
}

pub(super) fn controls(w: &mut World, section: NodeIdx, view: &Rc<Castle>, fields: Fields) {
    records::section(
        w,
        section,
        view,
        "Dependency candidates",
        move |w, section, v| {
            caption(
                w,
                section,
                "Load a candidate, review the terms above and use Declare candidate. Detected terms provide evidence only. Each page lists ten candidates and ten missing inputs.",
            );
            let [page_id, chosen] = records::fields(
                w,
                section,
                [
                    ("Dependency page", "1", 80.),
                    ("Candidate number or ID", "1", 250.),
                ],
            );
            let cache = Rc::new(RefCell::new(
                None::<(
                    lince_ailuros_project::ProjectId,
                    lince_ailuros_project::Generation,
                    BTreeMap<String, String>,
                    Rc<Catalog>,
                )>,
            ));
            let read = move |session: &Session| {
                if let Some((owner, generation, inputs, current)) = &*cache.borrow()
                    && owner == session.project()
                    && *generation == session.generation()
                    && *inputs == session.read_set()
                {
                    return current.clone();
                }
                let scan = Rc::new(Catalog::scan(session));
                *cache.borrow_mut() = Some((
                    session.project().clone(),
                    session.generation(),
                    session.read_set(),
                    scan.clone(),
                ));
                scan
            };
            let row = look::wrap_row(w, section);
            {
                let read = read.clone();
                let v = v.clone();
                look::button(w, row, "Load candidate", move |w| {
                    let Some(shared) = v.shared(w) else {
                        return v.say(w, "Open a project first.");
                    };
                    let scan = read(&shared.session.borrow());
                    match select(&scan, &records::string(w, chosen)) {
                        Ok(c) => {
                            fields.fill(w, c, scan.inventory.get(&c.item.id));
                            v.say(w, format!("Loaded {} for review.", c.item.id))
                        }
                        Err(e) => v.say(w, e),
                    }
                });
            }
            {
                let v = v.clone();
                look::button(w, row, "Declare candidate", move |w| {
                    let Some(shared) = v.shared(w) else {
                        return v.say(w, "Open a project first.");
                    };
                    let scan = Catalog::scan(&shared.session.borrow());
                    let result = select(&scan, &records::string(w, chosen))
                        .and_then(|c| fields.reviewed(w, c));
                    run(
                        w,
                        &v,
                        "Declare candidate",
                        result.map(|i| DependencyChange::Add(Box::new(i))),
                    )
                });
            }
            records::show(w, section, v, "Discovered inputs", move |w, s| {
                let n = records::string(w, page_id)
                    .parse::<usize>()
                    .ok()
                    .filter(|&n| n > 0)
                    .ok_or("Choose a page from 1.")?;
                Ok(page(&read(s), n, &records::string(w, chosen)))
            });
            super::metadata::controls(w, section, v);
        },
    )
}
