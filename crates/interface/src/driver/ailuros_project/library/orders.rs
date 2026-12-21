//! Resolve the approved order beside each actual occurrence. Two parts may
//! share a footprint and value without being the same purchase.
use super::{ELECTRONICS, ratings};
use lince_ailuros_project::session::Session;
use lince_ecad::{
    catalogue::component,
    kicad::{board::Placement, circuit::ProjectSheet},
};
use std::collections::{BTreeMap, BTreeSet};

struct Chosen {
    reference: String,
    footprint: String,
    label: String,
}

#[derive(Default)]
pub(crate) struct Orders {
    pub inputs: BTreeSet<String>,
    sheet: Option<ProjectSheet>,
    by_path: BTreeMap<String, usize>,
    by_reference: BTreeMap<String, usize>,
    repeated: BTreeSet<String>,
    chosen: Vec<Chosen>,
}

impl Orders {
    pub fn read(s: &Session) -> Result<Self, String> {
        let mut out = Self::default();
        let mut any = false;
        for (path, member) in s.sources() {
            let Some(name) = path.strip_prefix(ELECTRONICS) else {
                continue;
            };
            if !name.ends_with(".kicad_sch") && !name.ends_with(".kicad_pro") {
                continue;
            }
            out.inputs.insert(path.clone());
            if name.ends_with(".kicad_sch")
                && std::str::from_utf8(&member.bytes).is_ok_and(|text| {
                    text.contains("Ailuros Record") || text.contains("Ailuros Order")
                })
            {
                any = true;
            }
        }
        if !any {
            return Ok(out);
        }
        // A sheet without part orders still participates in invalidation.
        // Materialize the hierarchy only if an order needs resolving.
        let files = out
            .inputs
            .iter()
            .map(|path| {
                let name = path[ELECTRONICS.len()..].to_owned();
                (name, s.sources()[path].bytes.clone())
            })
            .collect();
        let project = ProjectSheet::read(&files)?;
        let mut seen = BTreeSet::new();
        let mut records = BTreeMap::new();
        for part in project.parts()? {
            if !seen.insert(part.reference.clone()) {
                out.repeated.insert(part.reference.clone());
            }
            let mut choices = BTreeSet::new();
            let mut paths = BTreeSet::new();
            for pin in part.pins.values() {
                let placement = project
                    .at(&pin.path)
                    .and_then(|page| page.symbol_by_uuid(&pin.symbol))
                    .ok_or_else(|| format!("Missing symbol at {}", part.path))?;
                choices.insert(placement.component_order()?);
                paths.insert(format!("{}/{}", pin.path.trim_end_matches('/'), pin.symbol));
            }
            if choices.len() != 1 {
                return Err(format!(
                    "Review the orders on every unit of {}.",
                    part.reference
                ));
            }
            let Some(Some((id, code))) = choices.into_iter().next() else {
                continue;
            };
            if !records.contains_key(id) {
                let record = ratings::read(s, id)?;
                let snapshot = ratings::current(s, &record)?;
                out.inputs.insert(component::path(id)?);
                out.inputs.extend(
                    snapshot
                        .assets
                        .iter()
                        .filter(|a| a.digest.is_some())
                        .map(|a| a.path.clone()),
                );
                for name in ["sym-lib-table", "fp-lib-table"] {
                    let path = format!("{ELECTRONICS}{name}");
                    if s.sources().contains_key(&path) {
                        out.inputs.insert(path);
                    }
                }
                records.insert(id.to_owned(), (record, snapshot.footprint));
            }
            let (record, footprint) = &records[id];
            if record.symbol != part.symbol || *footprint != part.footprint {
                return Err(format!(
                    "Reconcile {} with {id} before ordering.",
                    part.reference
                ));
            }
            let order = record.order(code)?;
            let label = format!(
                "{} {} · {} · {} revision {} · {id}",
                record.manufacturer, order.code, order.package, record.reference, record.revision
            );
            let n = out.chosen.len();
            for path in paths {
                if out.by_path.insert(path.clone(), n).is_some() {
                    return Err(format!("Two orders share the instance path {path}."));
                }
            }
            out.by_reference.insert(part.reference.clone(), n);
            out.chosen.push(Chosen {
                reference: part.reference,
                footprint: part.footprint,
                label,
            });
        }
        out.sheet = Some(project);
        Ok(out)
    }

    fn named(&self, reference: &str) -> Result<Option<&Chosen>, String> {
        let Some(index) = self.by_reference.get(reference) else {
            return Ok(None);
        };
        if self.repeated.contains(reference) {
            return Err(format!(
                "Choose a sheet instance to resolve the order for {reference}."
            ));
        }
        Ok(Some(&self.chosen[*index]))
    }

    pub fn bench(&self, reference: &str) -> Result<String, String> {
        Ok(self
            .named(reference)?
            .map_or_else(|| reference.to_owned(), |c| c.label.clone()))
    }

    pub fn board(&self, p: &Placement) -> Result<String, String> {
        let reference = p.reference().unwrap_or("");
        let item = match (self.sheet.as_ref(), p.path.as_deref()) {
            (Some(sheet), Some(path)) => match self.by_path.get(sheet.instance_path(path)) {
                Some(index) => Some(&self.chosen[*index]),
                None if self.by_reference.contains_key(reference) => {
                    return Err(format!(
                        "Reconcile the placement path of {reference} before ordering."
                    ));
                }
                _ => None,
            },
            _ => self.named(reference)?,
        };
        let package = match p.footprint.property("Value") {
            Some(value) if !value.is_empty() => format!("{} {value}", p.lib_id),
            _ => p.lib_id.clone(),
        };
        let Some(item) = item else { return Ok(package) };
        if item.reference != reference || item.footprint != p.lib_id {
            return Err(format!(
                "Reconcile {reference} with the approved order for {}.",
                item.reference
            ));
        }
        Ok(format!("{} · {package}", item.label))
    }
}
