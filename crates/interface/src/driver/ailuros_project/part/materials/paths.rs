//! Resolve material-backed DC resistances when the builder accepts a change.
//! The circuit consumes the resistor's normal Value. The power account consumes
//! an existing cable or jumper. Neither step invokes a specimen solver.
use super::super::super::{circuit, lamps};
use super::*;
use crate::driver::experiment::circuit::{Device, device, value};
use lince_ailuros_project::power::record::{self, PowerRecord, Stated};
use lince_ecad::kicad::{edit, sheet::SheetFile};
use lince_ecad::routing::{Conductor, extract};
use lince_specimen::properties::material::{Answer, query, to_si};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub(crate) const PATH: &str = "materials/paths.json";
const SCHEMA: &str = "ailuros.material-paths/1";

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
enum Owner {
    Resistor { file: String, uuid: String },
    Wire { part: String, revision: u32 },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Link {
    region: String,
    assigned: Assigned,
    owner: Owner,
    // Length, width and thickness in m and temperature in °C.
    dimensions: [f64; 4],
    ohms: f64,
    range: [f64; 2],
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Links {
    schema: String,
    targets: BTreeMap<String, Link>,
}

fn read(s: &Session) -> Result<Links, String> {
    let Some(bytes) = s.bytes_of(PATH) else {
        return Ok(Links {
            schema: SCHEMA.into(),
            targets: BTreeMap::new(),
        });
    };
    let links: Links = serde_json::from_slice(bytes).map_err(|e| format!("{PATH} · {e}"))?;
    if links.schema != SCHEMA
        || links.targets.values().any(|l| {
            !library::valid_assignment(&l.region)
                || !(l.range[0] > 0. && l.range[0] <= l.ohms && l.ohms <= l.range[1])
        })
    {
        return Err(format!("Review the material paths in {PATH}"));
    }
    Ok(links)
}

fn resistance(
    lib: &Library,
    assigned: &Assigned,
    dims: [f64; 4],
) -> Result<(f64, [f64; 2]), String> {
    let [length_m, width_m, thickness_m, celsius] = dims;
    let revision = lib.revision(assigned).ok_or("Missing material revision")?;
    let (name, unit, invert) = if revision.properties.contains_key("electrical_resistivity") {
        ("electrical_resistivity", "ohm m", false)
    } else {
        ("electrical_conductivity", "S/m", true)
    };
    if revision.directions.contains_key(name) {
        return Err("A directional property needs an oriented conductor model".into());
    }
    let (v, u) = match query(revision, name, None, celsius + 273.15) {
        Answer::Unavailable { reason, .. } => return Err(reason),
        Answer::Value {
            value,
            unit: given,
            uncertainty,
        } => {
            let (v, actual) = to_si(value, &given)?;
            if actual != unit {
                return Err(format!("{name} requires {unit}, found {given}"));
            }
            (
                v,
                to_si(uncertainty.ok_or("No property uncertainty")?, &given)?.0,
            )
        }
    };
    if !(v > u && u >= 0.) {
        return Err("Property interval reaches zero at this temperature".into());
    }
    let r = |p: f64| -> Result<f64, String> {
        let resolved = Conductor {
            material: extract::Material {
                resistivity_ohm_m: if invert { 1. / p } else { p },
                reference_c: celsius,
                alpha_per_k: 0.,
            },
            source: assigned.identity(),
            length_m,
            width_m,
            thickness_m,
            celsius,
        }
        .resolve()?;
        if !resolved.ohms.is_finite() || resolved.ohms <= 0. {
            return Err("Resistance outside the supported range".into());
        }
        Ok(resolved.ohms)
    };
    let (a, b) = (r(v - u)?, r(v + u)?);
    Ok((r(v)?, [a.min(b), a.max(b)]))
}

/// Resolve the UUID through the flattened project. A repeated subsheet has one
/// source property for all its instances and cannot be edited as one copy.
fn locate(s: &Session, target: &str, power: &PowerRecord) -> Result<(Owner, String), String> {
    if let Some(part) = target.strip_prefix("wire ") {
        let c = power
            .conductor(part)
            .ok_or("Choose an existing Power conductor")?;
        return Ok((
            Owner::Wire {
                part: part.into(),
                revision: c.revision,
            },
            c.ohms.to_string(),
        ));
    }
    let label = target
        .strip_prefix("resistor ")
        .ok_or("Use resistor R1 or wire W1")?;
    let parts = circuit::sheet(s)?.parts()?;
    let found: Vec<_> = parts.iter().filter(|p| p.reference == label).collect();
    let [part] = found.as_slice() else {
        return Err(format!("Choose one placed resistor named {label}"));
    };
    if device(&part.symbol) != Some(Device::Resistor) || part.pins.len() != 2 {
        return Err(format!("{label} is not a two-terminal resistor"));
    }
    let uuid = &part
        .pins
        .values()
        .next()
        .ok_or("Missing pin identity")?
        .symbol;
    if parts
        .iter()
        .filter(|p| p.pins.values().any(|pin| &pin.symbol == uuid))
        .count()
        != 1
        || part.pins.values().any(|pin| &pin.symbol != uuid)
    {
        return Err(
            "This property belongs to several placements. Separate the resistor first".into(),
        );
    }
    let mut found = None;
    for (file, bytes) in circuit::kicad_files(s) {
        if !file.ends_with(".kicad_sch") {
            continue;
        }
        let sheet = SheetFile::parse(&file, &bytes)?;
        if let Some(symbol) = sheet.symbol_by_uuid(uuid) {
            if found.is_some() {
                return Err("The resistor UUID is ambiguous".into());
            }
            found = Some((
                Owner::Resistor {
                    file,
                    uuid: uuid.clone(),
                },
                symbol.value.clone(),
            ));
        }
    }
    found.ok_or_else(|| "No writable sheet contains this resistor".into())
}

fn check(s: &Session, target: &str, link: &Link, power: &PowerRecord) -> Result<(), String> {
    let (owner, present) = locate(s, target, power)?;
    let same = match (&owner, &link.owner) {
        (Owner::Resistor { file, uuid }, Owner::Resistor { file: f, uuid: u }) => {
            file == f && uuid == u
        }
        (
            Owner::Wire { part, revision },
            Owner::Wire {
                part: p,
                revision: r,
            },
        ) => part == p && revision == r,
        _ => false,
    };
    if !same || value(&present) != Some(link.ohms) {
        return Err(format!(
            "The owner or resistance of {target} changed. Review its property link"
        ));
    }
    Ok(())
}

struct ChangeSet {
    power: PowerRecord,
    edits: Vec<Edit>,
    comments: Vec<String>,
    wire_changed: bool,
}

impl ChangeSet {
    fn start(s: &Session) -> Result<Self, String> {
        Ok(Self {
            power: PowerRecord::read(s.bytes_of(record::PATH)).map_err(|e| e.to_string())?,
            edits: Vec::new(),
            comments: Vec::new(),
            wire_changed: false,
        })
    }

    fn set(
        &mut self,
        s: &Session,
        lib: &Library,
        name: &str,
        region: &str,
        dimensions: [f64; 4],
    ) -> Result<Link, String> {
        let assigned = lib
            .assigned(region)
            .ok_or_else(|| format!("Assign {region} first or unlink {name}"))?
            .clone();
        let (ohms, range) = resistance(lib, &assigned, dimensions)?;
        let (mut owner, previous) = locate(s, name, &self.power)?;
        let target = name.split_once(' ').ok_or("Give a target")?.1;
        if matches!(owner, Owner::Wire { .. }) && circuit::sheet(s)
            .and_then(|sheet| sheet.parts())
            .is_ok_and(|parts| parts.iter().any(|p| p.reference == target && device(&p.symbol) == Some(Device::Resistor)))
        {
            return Err(format!("{target} already occurs as a sheet resistor. Resolve the duplicate first"));
        }
        if self.power.conductor(target).is_some() && matches!(owner, Owner::Resistor { .. }) {
            return Err(format!(
                "{target} already occurs as a power conductor. Resolve the duplicate first"
            ));
        }
        match &mut owner {
            Owner::Resistor { file, uuid } => {
                if value(&previous) != Some(ohms) {
                    self.edits.push(Edit::Sheet(edit::Edit {
                        file: file.clone(),
                        target: edit::Target::SymbolProperty {
                            uuid: uuid.clone(),
                            key: "Value".into(),
                        },
                        change: edit::Change::SetProperty {
                            value: ohms.to_string(),
                        },
                    }));
                }
                self.comments.push(format!("electronics/{file} · recompute circuit results and review timer comparisons using {target}"));
            }
            Owner::Wire { part, revision } => {
                let c = self
                    .power
                    .conductor(part)
                    .ok_or("The wire is missing")?
                    .clone();
                let source = format!("{} · {PATH} · {} °C", assigned.identity(), dimensions[3]);
                self.power
                    .set_conductor(part, c.kind, c.lead, ohms, (Stated::Estimated, &source))
                    .map_err(|e| e.to_string())?;
                *revision = self
                    .power
                    .conductor(part)
                    .ok_or("Power lost its conductor")?
                    .revision;
                self.wire_changed = true;
            }
        }
        self.comments.push(format!(
            "{name} · {previous} → {ohms:.8} Ω [{:.8}, {:.8}] · {region} · {} at {} °C",
            range[0],
            range[1],
            assigned.identity(),
            dimensions[3]
        ));
        Ok(Link {
            region: region.into(),
            assigned,
            owner,
            dimensions,
            ohms,
            range,
        })
    }

    fn finish(mut self, links: &Links) -> Result<(Vec<Edit>, Vec<String>), String> {
        if self.wire_changed {
            self.edits.push(Edit::Source {
                path: record::PATH.into(),
                bytes: self.power.bytes().map_err(|e| e.to_string())?,
            });
        }
        self.edits.push(Edit::Source {
            path: PATH.into(),
            bytes: serde_json::to_vec_pretty(links).map_err(|e| e.to_string())?,
        });
        Ok((self.edits, self.comments))
    }
}

pub(super) fn bind(
    s: &Session,
    name: &str,
    region: &str,
    dimensions: [f64; 4],
) -> Result<(Edit, String), String> {
    let mut links = read(s)?;
    let lib = Library::read_or_empty(s.bytes_of(library::PATH))?;
    if let Some((part, _)) = region.split_once('#') {
        layups::active(s, part)?;
    }
    let mut set = ChangeSet::start(s)?;
    let link = set.set(s, &lib, name, region, dimensions)?;
    if links.targets.iter().any(|(key, other)| {
        key != name
            && match (&link.owner, &other.owner) {
                (Owner::Resistor { file, uuid }, Owner::Resistor { file: f, uuid: u }) => {
                    file == f && uuid == u
                }
                (Owner::Wire { part, .. }, Owner::Wire { part: p, .. }) => part == p,
                _ => false,
            }
    }) {
        return Err("Unlink the old reference before binding this target again".into());
    }
    links.targets.insert(name.into(), link);
    let (edits, comments) = set.finish(&links)?;
    Ok((Edit::Batch(edits), comments.join(" · ")))
}

/// Publish only links affected by the proposed revision. A stale override
/// stops the batch before it can replace any material, sheet or power source.
pub(super) fn propagate(
    s: &Session,
    lib: &Library,
    edits: &mut Vec<Edit>,
    lines: &mut Vec<String>,
) -> Result<(), String> {
    let mut links = read(s)?;
    if links.targets.is_empty() {
        return Ok(());
    }
    let old = Library::read_or_empty(s.bytes_of(library::PATH))?;
    let mut set = ChangeSet::start(s)?;
    for (key, link) in &mut links.targets {
        if old.assigned(&link.region) == lib.assigned(&link.region) {
            continue;
        }
        if old.assigned(&link.region) != Some(&link.assigned) {
            return Err(format!("Review the previous material of {key}"));
        }
        check(s, key, link, &set.power)?;
        *link = set.set(s, lib, key, &link.region, link.dimensions)?;
    }
    if !set.comments.is_empty() {
        let (extra, comments) = set.finish(&links)?;
        edits.extend(extra);
        lines.extend(comments);
    }
    Ok(())
}

pub(super) fn status(s: &Session) -> Result<String, String> {
    let links = read(s)?;
    if links.targets.is_empty() {
        return Ok("No linked conductors".into());
    }
    let lib = Library::read_or_empty(s.bytes_of(library::PATH))?;
    let power = PowerRecord::read(s.bytes_of(record::PATH)).map_err(|e| e.to_string())?;
    let mut lines = Vec::new();
    for (name, link) in links.targets {
        let state = if lib.assigned(&link.region) != Some(&link.assigned)
            || resistance(&lib, &link.assigned, link.dimensions).ok()
                != Some((link.ohms, link.range))
        {
            "Review the source property".into()
        } else {
            check(s, &name, &link, &power)
                .err()
                .unwrap_or_else(|| "current".into())
        };
        let [l, w, t, c] = link.dimensions;
        lines.push(format!(
            "{name} · {} · {} · {l} × {w} × {t} m at {c} °C · {:.8} Ω [{:.8}, {:.8}] · {state}",
            link.region,
            link.assigned.identity(),
            link.ohms,
            link.range[0],
            link.range[1]
        ));
    }
    Ok(lines.join(" | "))
}

pub(super) fn controls(
    w: &mut World,
    section: NodeIdx,
    view: &Rc<Castle>,
    editor: &Rc<Editor>,
    m: &Rc<Materials>,
    part: NodeIdx,
    scope: NodeIdx,
) {
    caption(
        w,
        section,
        "Use the assigned electrical property at DC. Choose resistor R1 on the sheet or wire W1 in Power. Enter length mm, width mm, thickness µm and temperature °C.",
    );
    let row = look::wrap_row(w, section);
    caption(w, row, "Electrical target");
    let target_field = field(w, row, "Electrical target", "", 115.);
    caption(w, row, "Strip dimensions");
    let dims = field(w, row, "Strip dimensions", "", 160.);
    let (v, ed, m) = (view.clone(), editor.clone(), m.clone());
    look::button(w, row, "Use property", move |w| {
        m.pending.borrow_mut().take();
        let Some(shared) = v.shared(w) else {
            return v.say(w, "Open a project first.");
        };
        let result = (|| -> Result<String, String> {
            let mut region = target(&shared, &ed, &look::field_text(w, part))?;
            let area = look::field_text(w, scope);
            if !area.trim().is_empty() {
                region.push('#');
                region.push_str(area.trim());
            }
            let target = look::field_text(w, target_field);
            let dims = lamps::strip_dimensions(&look::field_text(w, dims))?;
            let session = shared.session.borrow();
            let (edit, report) = bind(&session, target.trim(), &region, dims)?;
            let lib = Library::read_or_empty(session.bytes_of(library::PATH))?;
            let assigned = lib
                .assigned(&region)
                .ok_or("Assign a material first")?
                .clone();
            *m.pending.borrow_mut() = Some(Assignment {
                owner: Rc::downgrade(&shared.session),
                generation: session.generation(),
                region,
                assigned,
                edit,
            });
            Ok(format!("{report} · Accept material or Keep old material"))
        })();
        w.set(
            m.effect,
            Arc::from(result.unwrap_or_else(|e| format!("Refused · {e}"))),
        );
    });
    let v = view.clone();
    look::button(w, row, "Unlink property", move |w| {
        let Some(shared) = v.shared(w) else {
            return v.say(w, "Open a project first.");
        };
        let name = look::field_text(w, target_field);
        let result = read(&shared.session.borrow()).and_then(|mut links| {
            links
                .targets
                .remove(name.trim())
                .ok_or("Choose a linked target")?;
            serde_json::to_vec_pretty(&links).map_err(|e| e.to_string())
        });
        match result {
            Ok(bytes) => super::super::super::apply_edit(
                w,
                &v,
                &shared,
                "Unlink property and keep the value",
                Edit::Source {
                    path: PATH.into(),
                    bytes,
                },
            ),
            Err(why) => v.say(w, why),
        }
    });
    let v = view.clone();
    look::status(w, section, "Linked conductors", move |w| {
        let Some(shared) = v.shared(w) else {
            return Arc::from("No project opened.");
        };
        let _ = w.get(shared.turn);
        Arc::from(status(&shared.session.borrow()).unwrap_or_else(|e| e))
    });
}
