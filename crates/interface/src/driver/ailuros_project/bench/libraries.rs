//! The parts a bench can take, searched in the three libraries a project holds (Workbench, the
//! third "Start with a blank bench" checkbox): **personal**, **project** and **supplier**.
//!
//! Every library is read from the project's own members, so a search works offline and reads the
//! same on another installation:
//!
//! - **Project**: every library the project's `electronics/sym-lib-table` names, each symbol read
//!   with the footprint its `Footprint` property names (else the footprint of its own name, the
//!   convention New component writes) and imported by [`local_part`], exactly as the sheet's
//!   projection imports it.
//! - **Personal**: the same, for a library whose file lies under `electronics/_personal/`, the
//!   folder a hand-off leaves out unless the recipient asks for local libraries.
//! - **Supplier**: every part kept from a catalogue under `electronics/parts/<library>/<key>/`,
//!   read back through its own codec ([`lince_ailuros_project::parts::pinned`]): its catalogue
//!   row, its inspection and the part its closure imports.
//!
//! **What is searched is what a library states.** A family is a word a library writes about the
//! part — the catalogue library and its description, a symbol's description or keywords, the
//! interface of the behavior model it links. A value is a typed parameter with its unit: a
//! catalogue parameter, a symbol `Value` that carries its unit, a single-resistor model's ohms.
//! `1k` without a unit is not read as one kilohm. A package is the footprint's name. A simulation
//! is a model this project holds and reads: a behavior model whose file and revision read and
//! check, or a supplier SPICE model the catalogue's inspection found with every pin mapped.
//! Nothing is inferred from a reference designator or a picture.

use std::collections::BTreeMap;
use std::path::Path;

use lince_ailuros_project::bench::parse_quantity;
use lince_ailuros_project::session::Session;
use lince_ecad::catalogue::{Capability, Package};
use lince_ecad::kicad::component::{
    LIBRARY as KEPT_LIBRARY, LimitKind, MODEL_DIGEST_PROPERTY, MODEL_PINS_PROPERTY, MODEL_PROPERTY,
    footprint_of,
    local_part, terminal_line,
};
use lince_ecad::kicad::library_table::{LibraryTable, TableKind};
use lince_ecad::kicad::symbol::{Symbol, SymbolLibrary};
use lince_ecad::{Part, Role};
use lince_mixed_signal::behavior;

use crate::driver::ailuros_project::circuit::kicad_files;

/// Where the KiCad project of a package lives.
const ELECTRONICS: &str = "electronics/";
/// Where a personal library lives inside the KiCad project.
const PERSONAL: &str = "_personal/";

/// Which library a part comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Source {
    Personal,
    Project,
    Supplier,
}

impl Source {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Source::Personal => "personal",
            Source::Project => "project",
            Source::Supplier => "supplier",
        }
    }
}

/// The behavior model a project symbol links, as a placement selects it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Linked {
    /// The project-relative model file.
    pub(crate) file: String,
    /// The model object id.
    pub(crate) model: String,
    /// The exact revision the link names.
    pub(crate) revision: String,
    /// The revision of the interface the model was written for: `1` of `resistor/1`.
    pub(crate) interface_revision: String,
    /// The SHA-256 of the model file's bytes the symbol pins (`Ailuros Model Digest`), checked
    /// against the file: what a placement's selection pins.
    pub(crate) digest: String,
}

/// A simulation the project can run for a part: what model, and which analyses it declares.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Model {
    pub(crate) what: String,
    pub(crate) analyses: Vec<String>,
}

/// A typed value a library states for a part.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Stated {
    /// In the unit's coherent SI base.
    pub(crate) value: f64,
    /// The unit symbol: `Ω`, `V`, `F`.
    pub(crate) unit: String,
    /// How the library states it, with where it came from.
    pub(crate) text: String,
}

/// One part a library offers.
#[derive(Clone, Debug)]
pub(crate) struct Candidate {
    pub(crate) source: Source,
    /// The library nickname, or the catalogue library.
    pub(crate) library: String,
    /// The symbol name, or the catalogue key.
    pub(crate) name: String,
    /// `Nickname:Name` of the symbol.
    pub(crate) lib_id: String,
    /// `Nickname:Name` of the footprint: the package.
    pub(crate) footprint: String,
    /// The symbol's `Value`, what a placed symbol carries.
    pub(crate) value: String,
    /// The reference designator prefix the symbol states (`R`, `J`), when it states one.
    pub(crate) prefix: Option<String>,
    /// The symbol units a placement draws, unit 1 first.
    pub(crate) units: Vec<u8>,
    /// How far its symbol's pins reach from the symbol's anchor along x, nm: what a placement
    /// keeps clear of everything already drawn. 0 when the project holds no symbol for it.
    pub(crate) reach_nm: i64,
    /// The unit each symbol pin is drawn in, by pin number; 0 for a pin every unit shares.
    pub(crate) pin_units: BTreeMap<String, u32>,
    /// The part as a board takes it, or why it cannot be taken.
    pub(crate) part: Result<Part, String>,
    pub(crate) families: Vec<String>,
    pub(crate) values: Vec<Stated>,
    /// Each rating with its unit and its source.
    pub(crate) ratings: Vec<String>,
    /// Symbol pin number to model port, from the model link.
    pub(crate) ports: BTreeMap<String, String>,
    /// The behavior model the symbol links, when it links one that reads and checks.
    pub(crate) link: Option<Linked>,
    pub(crate) models: Vec<Model>,
    /// What the model coverage lacks, in words.
    pub(crate) gaps: Vec<String>,
}

impl Candidate {
    /// How a result names it: `J1_Test · project library Ailuros`.
    pub(crate) fn title(&self) -> String {
        format!(
            "{} · {} library {}",
            self.name,
            self.source.name(),
            self.library
        )
    }
}

/// Every part of the project's three libraries, and what could not be read.
#[derive(Clone, Debug, Default)]
pub(crate) struct Libraries {
    pub(crate) parts: Vec<Candidate>,
    /// Libraries or kept parts that could not be read, each with why.
    pub(crate) unread: Vec<String>,
}

/// A property's value, when the symbol states a non-blank one.
fn stated<'a>(symbol: &'a Symbol, key: &str) -> Option<&'a str> {
    symbol
        .property(key)
        .map(|p| p.value.trim())
        .filter(|v| !v.is_empty())
}

/// The units a symbol draws: the `<unit>` of each `<name>_<unit>_<style>` child above 0.
fn units_of(symbol: &Symbol) -> Vec<u8> {
    let mut units: Vec<u8> = symbol
        .units
        .iter()
        .filter_map(|child| {
            let mut parts = child.rsplitn(3, '_');
            let _style = parts.next()?;
            parts.next()?.parse::<u8>().ok()
        })
        .filter(|unit| *unit > 0)
        .collect();
    units.sort_unstable();
    units.dedup();
    if units.is_empty() {
        units.push(1);
    }
    units
}

/// A designator prefix as a symbol states it: `R`, `R?` and `R1` all mean `R`.
fn prefix_of(reference: &str) -> Option<String> {
    let prefix: String = reference
        .trim()
        .chars()
        .take_while(|c| c.is_ascii_alphabetic())
        .collect();
    (!prefix.is_empty()).then_some(prefix)
}

/// The behavior model a symbol links (`Ailuros Model` = `<file>#<revision>`, pinned by `digest`),
/// read from the project and checked: the model it offers, or why it offers none. A file edited
/// since the link pinned it, or a link that pins nothing, offers none.
fn linked_model(
    session: &Session,
    link: &str,
    digest: Option<&str>,
) -> Result<(Model, Option<Stated>, String, Linked), String> {
    let (file, revision) = link
        .rsplit_once('#')
        .ok_or_else(|| format!("the model link {link:?} names no revision"))?;
    let bytes = session
        .bytes_of(file)
        .ok_or_else(|| format!("the linked model {file} is not in this project"))?;
    let definition = behavior::parse(bytes).map_err(|e| {
        format!(
            "the linked model {}",
            crate::driver::experiment::model::refused(file, bytes, &e)
        )
    })?;
    if definition.revision != revision {
        return Err(format!(
            "the link selects revision {revision} of {file}, which holds revision {}",
            definition.revision
        ));
    }
    crate::driver::experiment::model::pinned(file, digest, bytes)?;
    definition
        .check(&behavior::Limits::default())
        .map_err(|e| format!("the linked model {file} is refused: {e}"))?;
    // A model of one resistor states its value in ohms; any other model's value is its own
    // parameters', which a search does not guess.
    let ohms = match definition.elements.as_slice() {
        [only] if only.kind == "resistor" => only.fields.get("ohms").and_then(|ohms| match ohms {
            // Only a literal in plain ohms; a parameter or an expression is not one value.
            behavior::Value::Quantity { value, unit } if unit == "ohm" => Some(Stated {
                value: *value,
                unit: "Ω".to_owned(),
                text: format!("{value} Ω (behavior model {})", definition.id),
            }),
            _ => None,
        }),
        _ => None,
    };
    let (family, interface_revision) = definition.interface.split_once('/').ok_or_else(|| {
        format!(
            "the linked model {file} states interface {:?} without its revision",
            definition.interface
        )
    })?;
    let linked = Linked {
        file: file.to_owned(),
        model: definition.id.clone(),
        revision: definition.revision.clone(),
        interface_revision: interface_revision.to_owned(),
        digest: digest.unwrap_or_default().trim().to_owned(),
    };
    let family = family.to_owned();
    Ok((
        Model {
            what: format!(
                "behavior model {} revision {} ({}, interface {})",
                definition.id, definition.revision, file, definition.interface
            ),
            analyses: definition
                .analyses
                .iter()
                .map(ToString::to_string)
                .collect(),
        },
        ohms,
        family,
        linked,
    ))
}

/// One symbol of a project or personal library, as a candidate.
fn from_symbol(
    session: &Session,
    files: &BTreeMap<String, Vec<u8>>,
    source: Source,
    nickname: &str,
    symbol: &Symbol,
) -> Candidate {
    let lib_id = format!("{nickname}:{}", symbol.name);
    // A leaded part that states only its leads names no footprint: the breadboard takes it.
    let footprint = footprint_of(symbol, &lib_id);
    let value = stated(symbol, "Value").unwrap_or(&symbol.name).to_owned();
    let mut families: Vec<String> = ["Description", "ki_description", "ki_keywords"]
        .iter()
        .filter_map(|key| stated(symbol, key).map(str::to_owned))
        .collect();
    let mut values = Vec::new();
    if let Ok(q) = parse_quantity(&value) {
        values.push(Stated {
            value: q.value,
            unit: q.unit,
            text: format!("{} (symbol Value)", q.text),
        });
    }
    let mut ratings: Vec<String> = LimitKind::ALL
        .iter()
        .filter_map(|kind| {
            stated(symbol, kind.key())
                .map(|text| format!("{} {text} (package limit, {lib_id})", kind.name()))
        })
        .collect();
    if let Some(sheet) = stated(symbol, "Datasheet").filter(|d| *d != "~") {
        ratings.push(format!("datasheet: {sheet}"));
    }
    let ports: BTreeMap<String, String> = stated(symbol, MODEL_PINS_PROPERTY)
        .map(|map| {
            map.split(',')
                .filter_map(|pair| pair.split_once('='))
                .map(|(pin, port)| (pin.trim().to_owned(), port.trim().to_owned()))
                .collect()
        })
        .unwrap_or_default();
    let (mut models, mut gaps, mut linked) = (Vec::new(), Vec::new(), None);
    match stated(symbol, MODEL_PROPERTY) {
        Some(link) => match linked_model(session, link, stated(symbol, MODEL_DIGEST_PROPERTY)) {
            Ok((model, ohms, family, link)) => {
                models.push(model);
                values.extend(ohms);
                families.push(family);
                linked = Some(link);
            }
            Err(why) => gaps.push(why),
        },
        None => gaps.push(format!("{lib_id} links no behavior model")),
    }
    Candidate {
        source,
        library: nickname.to_owned(),
        name: symbol.name.clone(),
        part: local_part(files, &lib_id, &footprint),
        lib_id,
        footprint,
        value,
        prefix: stated(symbol, "Reference").and_then(prefix_of),
        units: units_of(symbol),
        reach_nm: symbol.pins.iter().map(|p| p.at[0].abs()).max().unwrap_or(0),
        pin_units: symbol
            .pins
            .iter()
            .map(|p| (p.number.clone(), p.unit))
            .collect(),
        families,
        values,
        ratings,
        ports,
        link: linked,
        models,
        gaps,
    }
}

/// One part kept from a catalogue, as a candidate.
fn from_kept(package: &Package) -> Candidate {
    let entry = &package.entry;
    let mut families = vec![entry.library.clone()];
    families.extend(entry.description.clone());
    for (name, field) in &entry.fields {
        let lower = name.to_ascii_lowercase();
        if (lower.contains("keyword") || lower.contains("family") || lower.contains("category"))
            && let Some(text) = field.text()
        {
            families.push(text.to_owned());
        }
    }
    let values = entry
        .parameters
        .iter()
        .map(|p| Stated {
            value: p.nominal.value,
            unit: p.nominal.unit.symbol().to_owned(),
            text: format!("{} {} (catalogue)", p.name, p.describe()),
        })
        .collect();
    let mut ratings: Vec<String> = entry
        .parameters
        .iter()
        .map(|p| {
            format!(
                "{} {} (from {} {} row {} field {}, revision {}{})",
                p.name,
                p.describe(),
                p.provenance.catalogue,
                p.provenance.library,
                p.provenance.key,
                p.provenance.field,
                p.provenance.revision,
                p.provenance
                    .datasheet
                    .as_ref()
                    .map(|d| format!(", datasheet {d}"))
                    .unwrap_or_default()
            )
        })
        .collect();
    ratings.extend(entry.unreadable.iter().map(|u| format!("unreadable: {u}")));
    let mut models = Vec::new();
    if package.inspection.offers(Capability::Simulation)
        && let Some(sim) = &package.inspection.simulation
    {
        models.push(Model {
            what: format!(
                "supplier SPICE model {}{}{}, every pin mapped",
                sim.device,
                sim.name
                    .as_ref()
                    .map(|n| format!(" {n}"))
                    .unwrap_or_default(),
                sim.library
                    .as_ref()
                    .map(|l| format!(" in {l}"))
                    .unwrap_or_default()
            ),
            analyses: vec!["spice".to_owned()],
        });
    }
    let gaps = if models.is_empty() {
        let mut gaps = vec![format!(
            "{} {} offers no simulation model with every pin mapped",
            entry.library, entry.key
        )];
        gaps.extend(package.inspection.notices.iter().cloned());
        gaps
    } else {
        Vec::new()
    };
    let ports = package
        .inspection
        .pins
        .iter()
        .filter_map(|p| match &p.model_pin {
            lince_ecad::catalogue::ModelPin::Mapped(m) => Some((p.symbol_pin.clone(), m.clone())),
            _ => None,
        })
        .collect();
    // Keeping lands the part in the project's own library as `Ailuros:<key>`, naming its
    // footprint `Ailuros:<footprint>` (`Package::library_edits`): that is the symbol a sheet and
    // the bench place, never the supplier's own library, which the project does not carry.
    let footprint = entry
        .footprint
        .split_once(':')
        .map_or(entry.footprint.as_str(), |(_, name)| name);
    Candidate {
        source: Source::Supplier,
        library: entry.library.clone(),
        name: entry.key.clone(),
        lib_id: format!("{KEPT_LIBRARY}:{}", entry.key),
        footprint: format!("{KEPT_LIBRARY}:{footprint}"),
        value: entry
            .field("Value")
            .and_then(|f| f.text())
            .unwrap_or(&entry.key)
            .to_owned(),
        prefix: None,
        units: vec![1],
        reach_nm: 0,
        pin_units: BTreeMap::new(),
        part: package.part(),
        families,
        values,
        ratings,
        ports,
        link: None,
        models,
        gaps,
    }
}

/// Every part the project's personal, project and supplier libraries hold.
pub(crate) fn collect(session: &Session) -> Libraries {
    let mut out = Libraries::default();
    let files = kicad_files(session);
    if let Some(bytes) = files.get(TableKind::Symbol.file()) {
        match LibraryTable::parse(TableKind::Symbol.file(), bytes) {
            Ok(table) => {
                for entry in table.entries() {
                    let path = match table.resolve(entry, Path::new("")) {
                        Ok(path) => path.to_string_lossy().into_owned(),
                        Err(why) => {
                            out.unread.push(why);
                            continue;
                        }
                    };
                    let source = if path.starts_with(PERSONAL) {
                        Source::Personal
                    } else {
                        Source::Project
                    };
                    let Some(bytes) = files.get(&path) else {
                        out.unread.push(format!(
                            "library {} names {ELECTRONICS}{path}, which the project does not hold",
                            entry.name
                        ));
                        continue;
                    };
                    match SymbolLibrary::parse(&path, bytes) {
                        Ok(library) => {
                            for symbol in library.symbols() {
                                out.parts.push(from_symbol(
                                    session,
                                    &files,
                                    source,
                                    &entry.name,
                                    symbol,
                                ));
                            }
                        }
                        Err(why) => out.unread.push(why),
                    }
                }
            }
            Err(why) => out.unread.push(why),
        }
    }
    // One candidate per kept part: its fork when it has one (the pinned closure with the local
    // edits), else its closure.
    let mut kept: BTreeMap<String, (bool, Package)> = BTreeMap::new();
    for (path, staged) in session.sources() {
        let Ok(place) = lince_ailuros_project::parts::place(path) else {
            continue;
        };
        let fork = match place.member {
            lince_ailuros_project::parts::Member::Fork => true,
            lince_ailuros_project::parts::Member::Closure => false,
            _ => continue,
        };
        let folder = place.folder();
        if kept.get(&folder).is_some_and(|(was_fork, _)| *was_fork) {
            continue;
        }
        match lince_ailuros_project::parts::pinned(path, &staged.bytes) {
            Ok(package) => {
                kept.insert(folder, (fork, package));
            }
            Err(why) => out.unread.push(why),
        }
    }
    // A kept part is one candidate: its supplier record, drawn with the symbol keeping put in the
    // project's library (its reference prefix and units). Without that symbol it cannot be
    // placed, and says so.
    for (_, package) in kept.values() {
        let mut candidate = from_kept(package);
        match out.parts.iter().position(|c| c.lib_id == candidate.lib_id) {
            Some(at) => {
                let symbol = out.parts.remove(at);
                candidate.prefix = symbol.prefix;
                candidate.units = symbol.units;
                candidate.reach_nm = symbol.reach_nm;
                candidate.pin_units = symbol.pin_units;
            }
            None => candidate.gaps.push(format!(
                "{} is not in the project's {KEPT_LIBRARY} library, so it cannot be placed; keep \
                 it again from 09 to land its symbol and footprint there",
                candidate.lib_id
            )),
        }
        out.parts.push(candidate);
    }
    out.parts
        .sort_by(|a, b| (a.source, &a.library, &a.name).cmp(&(b.source, &b.library, &b.name)));
    out
}

/// What a builder searches by. An empty field does not narrow the search.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Query {
    pub(crate) family: String,
    /// A typed value with its unit, read before searching.
    pub(crate) value: Option<(f64, String, String)>,
    pub(crate) package: String,
    /// `any`, or an analysis or model word: `dc`, `transient`, `spice`.
    pub(crate) simulation: String,
}

impl Query {
    /// The four fields as typed. A value without its unit is refused, as everywhere in Lince.
    pub(crate) fn read(
        family: &str,
        value: &str,
        package: &str,
        simulation: &str,
    ) -> Result<Query, String> {
        let value = match value.trim() {
            "" => None,
            text => {
                let q = parse_quantity(text).map_err(|e| format!("Search value: {e}"))?;
                Some((q.value, q.unit, q.text))
            }
        };
        Ok(Query {
            family: family.trim().to_lowercase(),
            value,
            package: package.trim().to_lowercase(),
            simulation: simulation.trim().to_lowercase(),
        })
    }

    pub(crate) fn matches(&self, c: &Candidate) -> bool {
        let family = self.family.is_empty()
            || c.families
                .iter()
                .any(|f| f.to_lowercase().contains(&self.family));
        let value = match &self.value {
            None => true,
            Some((want, unit, _)) => c.values.iter().any(|s| {
                &s.unit == unit && (s.value - want).abs() <= 1e-9 * want.abs().max(s.value.abs())
            }),
        };
        let package = self.package.is_empty() || c.footprint.to_lowercase().contains(&self.package);
        let simulation = match self.simulation.as_str() {
            "" => true,
            "any" => !c.models.is_empty(),
            word => c.models.iter().any(|m| {
                m.analyses.iter().any(|a| a.to_lowercase().contains(word))
                    || m.what.to_lowercase().contains(word)
            }),
        };
        family && value && package && simulation
    }

    /// The query in words, for the results line.
    pub(crate) fn describe(&self) -> String {
        let mut said = Vec::new();
        if !self.family.is_empty() {
            said.push(format!("family {:?}", self.family));
        }
        if let Some((_, _, text)) = &self.value {
            said.push(format!("value {text}"));
        }
        if !self.package.is_empty() {
            said.push(format!("package {:?}", self.package));
        }
        if !self.simulation.is_empty() {
            said.push(format!("simulation {:?}", self.simulation));
        }
        if said.is_empty() {
            "every part".to_owned()
        } else {
            said.join(", ")
        }
    }
}

/// The candidates `query` matches, by their index in `libraries.parts`.
pub(crate) fn search(libraries: &Libraries, query: &Query) -> Vec<usize> {
    libraries
        .parts
        .iter()
        .enumerate()
        .filter(|(_, c)| query.matches(c))
        .map(|(i, _)| i)
        .collect()
}

/// A terminal role in words.
pub(crate) fn role_name(role: &Role) -> &'static str {
    match role {
        Role::Passive => "passive",
        Role::Input => "input",
        Role::Output => "output",
        Role::PowerSource => "power source",
        Role::Supply => "supply",
        Role::ReferenceSource => "reference source",
        Role::Reference => "reference",
    }
}

/// The model coverage in one line: each model with its analyses, or why there is none and what
/// that leaves unavailable. A part with no model stays placeable.
pub(crate) fn coverage(c: &Candidate) -> String {
    if c.models.is_empty() {
        return format!(
            "no simulation model: the part can still be placed; readings through it are \
             unavailable until a model is linked ({})",
            c.gaps.join("; ")
        );
    }
    c.models
        .iter()
        .map(|m| {
            if m.analyses.is_empty() {
                m.what.clone()
            } else {
                format!("{}: {}", m.what, m.analyses.join(", "))
            }
        })
        .collect::<Vec<_>>()
        .join("; ")
}

/// The terminal map: each pin, its name, its pad and land, its role and its model port.
pub(crate) fn terminal_map(c: &Candidate) -> String {
    match &c.part {
        Err(why) => format!("no terminal map: {why}"),
        Ok(part) => part
            .terminals
            .values()
            .map(|t| {
                let port = c
                    .ports
                    .get(&t.pin)
                    .map(|p| format!(", model port {p}"))
                    .unwrap_or_default();
                format!(
                    "{} {} ({}{port})",
                    terminal_line(t),
                    t.label,
                    role_name(&t.role)
                )
            })
            .collect::<Vec<_>>()
            .join("; "),
    }
}

/// Everything a builder inspects in place: where the part is from, its ratings, its terminal
/// map and its model coverage.
pub(crate) fn inspect(c: &Candidate) -> String {
    let family = if c.families.is_empty() {
        "no family stated".to_owned()
    } else {
        c.families.join(" · ")
    };
    let values = if c.values.is_empty() {
        "no typed value stated".to_owned()
    } else {
        c.values
            .iter()
            .map(|v| v.text.clone())
            .collect::<Vec<_>>()
            .join("; ")
    };
    let ratings = if c.ratings.is_empty() {
        "none stated".to_owned()
    } else {
        c.ratings.join("; ")
    };
    format!(
        "{} · symbol {} · package {}\nFamily: {family}\nValue: {values}\nRatings: {ratings}\n\
         Terminal map: {}\nModel coverage: {}",
        c.title(),
        c.lib_id,
        if c.footprint.is_empty() {
            "none: a leaded part whose leads a breadboard takes"
        } else {
            c.footprint.as_str()
        },
        terminal_map(c),
        coverage(c)
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::driver::ailuros_project::bench::seat::tests::divider;
    use lince_ailuros_project::session::Edit;

    fn names(libraries: &Libraries, query: &Query) -> Vec<String> {
        search(libraries, query)
            .into_iter()
            .map(|i| libraries.parts[i].name.clone())
            .collect()
    }

    fn query(family: &str, value: &str, package: &str, simulation: &str) -> Query {
        Query::read(family, value, package, simulation).expect("the query reads")
    }

    #[test]
    fn the_project_library_is_searched_by_what_it_states() {
        let session = divider();
        let libraries = collect(&session);
        assert!(libraries.unread.is_empty(), "{:?}", libraries.unread);
        assert_eq!(names(&libraries, &Query::default()), ["J1_Test", "R_Test"]);
        let j1 = &libraries.parts[0];
        assert_eq!(j1.source, Source::Project);
        assert_eq!(j1.lib_id, "Ailuros:J1_Test");
        assert_eq!(j1.footprint, "Ailuros:J1_Test");
        assert_eq!(j1.prefix.as_deref(), Some("J"));
        assert_eq!(j1.units, [1]);

        // By package.
        assert_eq!(names(&libraries, &query("", "", "r_test", "")), ["R_Test"]);
        // R_Test's Value is `1k`, which states no unit, so it is not one kilohm.
        assert!(names(&libraries, &query("", "1 kΩ", "", "")).is_empty());
        // Neither symbol links a model.
        assert!(names(&libraries, &query("", "", "", "any")).is_empty());
        assert!(coverage(j1).starts_with("no simulation model: the part can still be placed"));
        // A value without its unit is refused, as everywhere in Lince.
        let refused = Query::read("", "1k", "", "").expect_err("no unit");
        assert!(refused.contains("explicit unit"), "{refused}");
        // The terminal map names each pin with its pad and role.
        let map = terminal_map(j1);
        assert_eq!(map.matches("passive").count(), 3, "{map}");
    }

    /// A resistor model of exactly the shape New component → Behavior writes, linked to R_Test.
    #[test]
    fn a_linked_behavior_model_is_found_by_family_value_and_simulation() {
        let mut session = divider();
        let document = serde_json::json!({
            "schema": behavior::SCHEMA,
            "id": "resistor-1000-ohm",
            "revision": "1",
            "interface": "resistor/1",
            "evaluator": behavior::EVALUATORS[0],
            "ports": ["A", "B"],
            "elements": [
                {"id": "body", "kind": "resistor", "pins": ["A", "B"],
                 "ohms": {"value": 1000.0, "unit": "ohm"}}
            ],
            "analyses": ["dc", "transient"],
            "limits": {"value": "1000 ohm", "temperature": "unmodeled"},
            "provenance": {"origin": "authored in New component → Behavior",
                           "validation": "analytic only"},
        });
        let model = serde_json::to_vec_pretty(&document).expect("writes");
        let digest = lince_ailuros_project::session::sha256_hex(&model);
        let edit = Edit::Source {
            path: "experiments/resistor-1000-ohm.json".to_owned(),
            bytes: model,
        };
        let preview = session.preview(&edit).expect("it previews");
        session.apply(preview).expect("it applies");

        let mut files = kicad_files(&session);
        let text = String::from_utf8(files["Ailuros.kicad_sym"].clone()).expect("text");
        let anchor =
            "(property \"Value\" \"1k\" (at 5.08 -1.27 0) (effects (font (size 1.27 1.27))))";
        assert!(
            text.contains(anchor),
            "the example's R_Test states its value"
        );
        let linked = text.replace(
            anchor,
            &format!(
                "{anchor}\n      (property \"{MODEL_PROPERTY}\" \
                 \"experiments/resistor-1000-ohm.json#1\" (at 0 0 0) (effects (hide yes)))\n      \
                 (property \"{MODEL_PINS_PROPERTY}\" \"1=A,2=B\" (at 0 0 0) (effects (hide yes)))\n      \
                 (property \"{MODEL_DIGEST_PROPERTY}\" \"{digest}\" (at 0 0 0) (effects (hide yes)))"
            ),
        );
        files.insert("Ailuros.kicad_sym".to_owned(), linked.clone().into_bytes());
        let library = SymbolLibrary::parse("Ailuros.kicad_sym", linked.as_bytes()).expect("parses");
        let r = from_symbol(
            &session,
            &files,
            Source::Project,
            "Ailuros",
            library.symbol("R_Test").expect("R_Test"),
        );
        assert!(r.gaps.is_empty(), "{:?}", r.gaps);
        assert_eq!(
            r.link,
            Some(Linked {
                file: "experiments/resistor-1000-ohm.json".to_owned(),
                model: "resistor-1000-ohm".to_owned(),
                revision: "1".to_owned(),
                interface_revision: "1".to_owned(),
                digest: digest.clone(),
            })
        );
        assert_eq!(
            r.ports,
            BTreeMap::from([
                ("1".to_owned(), "A".to_owned()),
                ("2".to_owned(), "B".to_owned())
            ])
        );
        let one = Libraries {
            parts: vec![r],
            unread: Vec::new(),
        };
        assert_eq!(names(&one, &query("resistor", "", "", "")), ["R_Test"]);
        assert_eq!(names(&one, &query("", "1 kΩ", "", "")), ["R_Test"]);
        assert!(names(&one, &query("", "1.1 kΩ", "", "")).is_empty());
        assert!(names(&one, &query("", "1 kV", "", "")).is_empty());
        assert_eq!(names(&one, &query("", "", "", "dc")), ["R_Test"]);
        assert_eq!(names(&one, &query("", "", "", "transient")), ["R_Test"]);
        assert!(names(&one, &query("", "", "", "spice")).is_empty());
        let shown = inspect(&one.parts[0]);
        assert!(
            shown.contains(
                "Model coverage: behavior model resistor-1000-ohm revision 1 \
                 (experiments/resistor-1000-ohm.json, interface resistor/1): dc, transient"
            ),
            "{shown}"
        );

        // A link to a revision the file does not hold is a gap, not a model.
        let stale = linked.replace(".json#1", ".json#2");
        let library = SymbolLibrary::parse("Ailuros.kicad_sym", stale.as_bytes()).expect("parses");
        let r = from_symbol(
            &session,
            &files,
            Source::Project,
            "Ailuros",
            library.symbol("R_Test").expect("R_Test"),
        );
        assert!(r.models.is_empty() && r.link.is_none());
        assert!(r.gaps[0].contains("selects revision 2"), "{:?}", r.gaps);
    }

    /// The Lince parts sample's R-10K-0805, fetched from the sample placed in a scratch directory
    /// and kept in the project as its pinned closure, exactly as 09 keeps a supplier part.
    #[test]
    fn a_kept_supplier_part_is_searched_offline() {
        use crate::driver::parts::samples;
        use lince_ecad::catalogue::mirror;
        let dir = tempfile::tempdir().expect("a scratch directory");
        // The Lince parts sample, placed as a person keeps it; `place` runs its own runtime, so
        // it comes before this one.
        samples::place(dir.path(), false).expect("the parts sample is placed");
        let runtime = tokio::runtime::Runtime::new().expect("a runtime for the catalogue");
        let package = runtime.block_on(async {
            let mut catalogue = mirror::open(dir.path(), samples::FILE)
                .await
                .expect("the catalogue opens");
            let fetched = catalogue
                .fetch("Resistors", "R-10K-0805")
                .await
                .expect("the resistor fetches");
            catalogue.close().await.expect("the catalogue closes");
            fetched.package()
        });
        let mut session = divider();
        let edit = Edit::Source {
            path: "electronics/parts/Resistors/R-10K-0805/closure.json".to_owned(),
            bytes: package.save().expect("the closure saves"),
        };
        let preview = session.preview(&edit).expect("it previews");
        session.apply(preview).expect("it applies");
        // The catalogue is gone: what follows reads the project alone.
        drop(dir);

        let libraries = collect(&session);
        assert!(libraries.unread.is_empty(), "{:?}", libraries.unread);
        let r = libraries
            .parts
            .iter()
            .find(|c| c.source == Source::Supplier)
            .expect("the kept part is a supplier candidate");
        assert_eq!(r.title(), "R-10K-0805 · supplier library Resistors");
        // It places as the symbol keeping lands in the project's own library; this project
        // holds only its closure, so the candidate says it cannot be placed yet.
        assert_eq!(r.lib_id, "Ailuros:R-10K-0805");
        assert_eq!(r.footprint, "Ailuros:R_0805_Round");
        assert!(
            r.gaps
                .iter()
                .any(|g| g.contains("Ailuros:R-10K-0805 is not in the project's Ailuros library")),
            "{:?}",
            r.gaps
        );
        assert_eq!(
            names(&libraries, &query("", "10 kΩ", "", "")),
            ["R-10K-0805"]
        );
        assert!(names(&libraries, &query("", "4.7 kΩ", "", "")).is_empty());
        assert_eq!(
            names(&libraries, &query("", "", "0805", "")),
            ["R-10K-0805"]
        );
        assert_eq!(
            names(&libraries, &query("thick-film", "", "", "")),
            ["R-10K-0805"]
        );
        // Its symbol maps both pins to the SPICE resistor, so the inspection offers it.
        assert_eq!(
            names(&libraries, &query("", "", "", "spice")),
            ["R-10K-0805"]
        );
        let shown = inspect(r);
        assert!(shown.contains("Resistance 10 kΩ"), "{shown}");
        assert!(
            shown.contains("from "),
            "the rating names its source: {shown}"
        );
    }
}
