//! The project's sheet hierarchy read as one design (Ailuros 13, "Compile the chosen hierarchy,
//! parameters and pin mappings into solve groups for `lince-network-solver`.").
//!
//! The root sheet is the one beside the project's `.kicad_pro` ([`super::selected::Sheet::of`]).
//! Every sub-sheet it places is read from the session's own staged bytes, by the `Sheetfile`
//! name the placement states, and the whole tree is flattened by `lince-ecad`'s
//! [`flatten`]: one partition of terminals, each held by its sheet instance path, its symbol's
//! UUID and its pin number. A sheet placed twice is two instances with two paths, so its parts
//! occur twice and its local nets stay apart.
//!
//! **Parameters.** A placed sub-sheet's fields other than `Sheetname` and `Sheetfile` are the
//! parameters of that placement. A part's `Value` or `Sim.Params` that writes `${NAME}` takes
//! `NAME` from the nearest placement that states it, walking up to the root, and then from the
//! project's `text_variables` — KiCad's own text-variable rule. A name nothing defines is never
//! guessed: [`Hierarchy::substitute`] refuses it and the part is reported as having no model.
//!
//! **Designators.** A part is named the way its sheet instance annotates it (the symbol's
//! `instances` entry for that path), so the two placements of one sheet answer `R3` and `R5`
//! rather than `R1` twice.

use std::collections::BTreeMap;

use lince_ailuros_project::session::sha256_hex;
use lince_ecad::kicad::project::{Json, ProjectFile};
use lince_ecad::kicad::sheet::{MAX_SHEET_DEPTH, SheetFile, SheetGraph, SymbolInstance, flatten};
use lince_ecad::kicad::symbol::Symbol;

/// The most sheet instances one design is compiled with.
pub const MAX_INSTANCES: usize = 1_024;

/// The root sheet's instance path.
pub const ROOT: &str = "/";

/// One placement of a sheet: the root, or a sub-sheet where its parent places it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Instance {
    /// Its sheet instance path: `/` for the root, `/<sheet-uuid>/…` below it.
    pub path: String,
    /// Its file, by its name inside the KiCad project (`stage.kicad_sch`).
    pub file: String,
    /// The `Sheetname` it is placed under; empty for the root.
    pub name: String,
    /// The instance that places it; `None` for the root.
    pub parent: Option<String>,
    /// The parameters this placement states: every field of its sheet symbol but `Sheetname`
    /// and `Sheetfile`.
    pub parameters: BTreeMap<String, String>,
}

/// One placed symbol in one sheet instance.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Occurrence {
    /// The file the symbol is drawn in, by its name inside the KiCad project.
    pub file: String,
    /// Its designator in this instance.
    pub reference: String,
    /// Its pin numbers, in pin-number order.
    pub pins: Vec<String>,
}

/// A project's sheet hierarchy, read and flattened once.
pub struct Hierarchy {
    /// The package directory the KiCad project lives in, with its trailing `/`.
    dir: String,
    /// The root sheet's name inside the KiCad project.
    root: String,
    /// Every sheet file the hierarchy places, by its name inside the KiCad project.
    files: BTreeMap<String, SheetFile>,
    /// The flattened partition.
    pub graph: SheetGraph,
    /// Every sheet instance, by path.
    instances: BTreeMap<String, Instance>,
    /// Every placed symbol, by sheet instance path and symbol UUID.
    occurrences: BTreeMap<(String, String), Occurrence>,
    /// The project's text variables.
    variables: BTreeMap<String, String>,
    /// The project file's package path, when its variables are part of the design.
    project: Option<String>,
    /// SHA-256 of the root's bytes when it is the whole design; otherwise of every file's
    /// digest and every project variable, so any change to any of them is a new design.
    digest: String,
}

impl Hierarchy {
    /// Read the hierarchy under `root_path` (a package path such as
    /// `electronics/divider.kicad_sch`). `fetch` gives a member's staged bytes; `project` is the
    /// project file's package path and bytes, whose `text_variables` are parameters too.
    pub fn read<'a>(
        root_path: &str,
        fetch: impl Fn(&str) -> Option<&'a [u8]>,
        project: Option<(&str, &[u8])>,
    ) -> Result<Hierarchy, String> {
        let (dir, root) = match root_path.rsplit_once('/') {
            Some((dir, name)) => (format!("{dir}/"), name.to_owned()),
            None => (String::new(), root_path.to_owned()),
        };
        let mut digests: BTreeMap<String, String> = BTreeMap::new();
        let mut load = |name: &str| -> Result<SheetFile, String> {
            let package = format!("{dir}{name}");
            let bytes = fetch(&package)
                .ok_or_else(|| format!("{package} is not staged in this revision"))?;
            digests.insert(name.to_owned(), sha256_hex(bytes));
            SheetFile::parse(&package, bytes)
                .map_err(|e| format!("{package} could not be read as a sheet: {e}"))
        };

        let mut files: BTreeMap<String, SheetFile> = BTreeMap::new();
        files.insert(root.clone(), load(&root)?);
        let mut instances: BTreeMap<String, Instance> = BTreeMap::new();
        instances.insert(
            ROOT.to_owned(),
            Instance {
                path: ROOT.to_owned(),
                file: root.clone(),
                name: String::new(),
                parent: None,
                parameters: BTreeMap::new(),
            },
        );
        let mut pending = vec![(ROOT.to_owned(), root.clone(), 0usize)];
        while let Some((path, name, depth)) = pending.pop() {
            if depth > MAX_SHEET_DEPTH {
                return Err(format!(
                    "{dir}{name}: the sheet hierarchy is deeper than {MAX_SHEET_DEPTH} instances \
                     at {path}"
                ));
            }
            let children = placed(&files[&name], &path)?;
            for child in children {
                if instances.len() >= MAX_INSTANCES {
                    return Err(format!(
                        "the design places more than {MAX_INSTANCES} sheet instances"
                    ));
                }
                if !files.contains_key(&child.file) {
                    let file = load(&child.file)?;
                    files.insert(child.file.clone(), file);
                }
                if instances.contains_key(&child.path) {
                    return Err(format!(
                        "the sheet instance path {} occurs twice; sheet UUIDs must be unique",
                        child.path
                    ));
                }
                pending.push((child.path.clone(), child.file.clone(), depth + 1));
                instances.insert(child.path.clone(), child);
            }
        }
        let graph = flatten(&files, &root)
            .map_err(|e| format!("{root_path} could not be partitioned: {e}"))?;

        let root_uuid = files[&root].uuid().to_owned();
        let mut occurrences = BTreeMap::new();
        for instance in instances.values() {
            let file = &files[&instance.file];
            let full = if instance.path == ROOT {
                format!("/{root_uuid}")
            } else {
                format!("/{root_uuid}{}", instance.path)
            };
            for symbol in file.symbols() {
                let mut pins: Vec<String> = file
                    .pin_anchors(symbol)?
                    .into_iter()
                    .map(|(number, _, _)| number)
                    .collect();
                pins.sort();
                pins.dedup();
                let reference = symbol
                    .instances
                    .iter()
                    .find(|i| i.path == full || (instance.path == ROOT && i.path == ROOT))
                    .map(|i| i.reference.clone())
                    .filter(|r| !r.trim().is_empty())
                    .unwrap_or_else(|| symbol.reference.clone());
                occurrences.insert(
                    (instance.path.clone(), symbol.uuid.clone()),
                    Occurrence {
                        file: instance.file.clone(),
                        reference,
                        pins,
                    },
                );
            }
        }

        let mut variables = BTreeMap::new();
        let mut project_path = None;
        if let Some((path, bytes)) = project {
            let file = ProjectFile::parse(path, bytes)
                .map_err(|e| format!("{path} could not be read as a KiCad project: {e}"))?;
            if let Some(Json::Object(members)) = file.value().get("text_variables") {
                for (key, value) in members {
                    let text = match value {
                        Json::Text(text) | Json::Number(text) => text.clone(),
                        _ => continue,
                    };
                    variables.insert(key.clone(), text);
                }
            }
            if !variables.is_empty() {
                project_path = Some(path.to_owned());
            }
        }

        let digest = if files.len() == 1 && variables.is_empty() {
            digests[&root].clone()
        } else {
            let mut whole = String::new();
            for (name, digest) in &digests {
                whole.push_str(&format!("sheet {name} {digest}\n"));
            }
            for (key, value) in &variables {
                whole.push_str(&format!("variable {key}={value}\n"));
            }
            sha256_hex(whole.as_bytes())
        };
        Ok(Hierarchy {
            dir,
            root,
            files,
            graph,
            instances,
            occurrences,
            variables,
            project: project_path,
            digest,
        })
    }

    /// The root sheet's package path.
    pub fn root_path(&self) -> String {
        format!("{}{}", self.dir, self.root)
    }

    /// The package path of a file the hierarchy names.
    pub fn package(&self, name: &str) -> String {
        format!("{}{name}", self.dir)
    }

    /// The design's digest: see [`Hierarchy`].
    pub fn digest(&self) -> &str {
        &self.digest
    }

    /// Every member the design is read from: the root sheet first, then every other sheet it
    /// places, then the project file when its variables are parameters.
    pub fn members(&self) -> Vec<String> {
        let mut out = vec![self.root_path()];
        out.extend(
            self.files
                .keys()
                .filter(|name| **name != self.root)
                .map(|name| self.package(name)),
        );
        out.extend(self.project.clone());
        out
    }

    /// How many instances place `file`: more than one means its parts' fields are shared.
    pub fn placements(&self, file: &str) -> usize {
        self.instances.values().filter(|i| i.file == file).count()
    }

    /// Every placed symbol, by sheet instance path and symbol UUID.
    pub fn occurrences(&self) -> impl Iterator<Item = (&(String, String), &Occurrence)> {
        self.occurrences.iter()
    }

    /// One placed symbol.
    pub fn occurrence(&self, path: &str, symbol: &str) -> Option<&Occurrence> {
        self.occurrences.get(&(path.to_owned(), symbol.to_owned()))
    }

    /// The symbol an occurrence is, as its file draws it.
    pub fn symbol(&self, path: &str, uuid: &str) -> Option<&SymbolInstance> {
        let occurrence = self.occurrence(path, uuid)?;
        self.files.get(&occurrence.file)?.symbol_by_uuid(uuid)
    }

    /// The library definition an occurrence's file carries for it.
    pub fn library(&self, path: &str, uuid: &str) -> Option<&Symbol> {
        let occurrence = self.occurrence(path, uuid)?;
        let file = self.files.get(&occurrence.file)?;
        let lib_id = &file.symbol_by_uuid(uuid)?.lib_id;
        file.lib_symbols().iter().find(|s| &s.name == lib_id)
    }

    /// Every occurrence a designator names, as (sheet instance path, symbol UUID).
    pub fn by_reference(&self, reference: &str) -> Vec<(String, String)> {
        self.occurrences
            .iter()
            .filter(|(_, o)| o.reference == reference)
            .map(|(key, _)| key.clone())
            .collect()
    }

    /// Every occurrence of a symbol UUID, as sheet instance paths.
    pub fn paths_of(&self, uuid: &str) -> Vec<String> {
        self.occurrences
            .keys()
            .filter(|(_, symbol)| symbol == uuid)
            .map(|(path, _)| path.clone())
            .collect()
    }

    /// Where a sheet instance is, as a builder reads it: empty for the root, otherwise the sheet
    /// names from the root down, such as `Stage B`.
    pub fn place(&self, path: &str) -> String {
        let mut names = Vec::new();
        let mut at = Some(path);
        while let Some(p) = at {
            let Some(instance) = self.instances.get(p) else {
                break;
            };
            if instance.parent.is_some() {
                names.push(if instance.name.is_empty() {
                    instance.file.clone()
                } else {
                    instance.name.clone()
                });
            }
            at = instance.parent.as_deref();
        }
        names.reverse();
        names.join(" / ")
    }

    /// `R3`, or `R3 on Stage B` below the root: a part as the builder drew it.
    pub fn part(&self, path: &str, uuid: &str) -> String {
        let reference = self
            .occurrence(path, uuid)
            .map_or_else(|| uuid.to_owned(), |o| o.reference.clone());
        let place = self.place(path);
        if place.is_empty() {
            reference
        } else {
            format!("{reference} on {place}")
        }
    }

    /// `text` with every `${NAME}` replaced by the parameter the instance at `path` sees.
    ///
    /// The nearest placement that states `NAME` wins, walking up to the root, then the
    /// project's text variables. A name nothing defines, an unclosed `${`, and a parameter whose
    /// own value names another are refused rather than guessed.
    pub fn substitute(&self, path: &str, text: &str) -> Result<String, String> {
        let mut out = String::with_capacity(text.len());
        let mut rest = text;
        while let Some(start) = rest.find("${") {
            out.push_str(&rest[..start]);
            let after = &rest[start + 2..];
            let end = after
                .find('}')
                .ok_or_else(|| format!("{text:?} opens a parameter it never closes"))?;
            let name = &after[..end];
            let value = self.lookup(path, name).ok_or_else(|| {
                format!(
                    "{text:?} names the parameter {name}, which no sheet placing it and no \
                     project variable defines"
                )
            })?;
            if value.contains("${") {
                return Err(format!(
                    "the parameter {name} is itself written with a parameter ({value:?}); give \
                     it a value"
                ));
            }
            out.push_str(value);
            rest = &after[end + 1..];
        }
        out.push_str(rest);
        Ok(out)
    }

    /// The parameter `name` as the instance at `path` sees it.
    fn lookup(&self, path: &str, name: &str) -> Option<&str> {
        let mut at = Some(path);
        while let Some(p) = at {
            let Some(instance) = self.instances.get(p) else {
                break;
            };
            if let Some(value) = instance.parameters.get(name) {
                return Some(value.as_str());
            }
            at = instance.parent.as_deref();
        }
        self.variables.get(name).map(String::as_str)
    }
}

/// The sub-sheets `file` places, as instances under `path`, each with its parameters.
fn placed(file: &SheetFile, path: &str) -> Result<Vec<Instance>, String> {
    let mut out = Vec::new();
    for child in file.sheets() {
        let name = child.file.as_str();
        if name.trim().is_empty()
            || name.starts_with('/')
            || name.contains('\\')
            || name.split('/').any(|part| part == ".." || part == ".")
        {
            return Err(format!(
                "{}: sheet {:?} names {:?}, which is not a file inside the project",
                file.source().where_is(child.node),
                child.name,
                child.file
            ));
        }
        let mut parameters = BTreeMap::new();
        if let Some(node) = file.source().node(child.node) {
            for property in node.children("property") {
                let (Some(key), Some(value)) = (property.text(1), property.text(2)) else {
                    continue;
                };
                if !matches!(key, "Sheetname" | "Sheetfile" | "Sheet name" | "Sheet file") {
                    parameters.insert(key.to_owned(), value.to_owned());
                }
            }
        }
        out.push(Instance {
            path: if path == ROOT {
                format!("/{}", child.uuid)
            } else {
                format!("{path}/{}", child.uuid)
            },
            file: name.to_owned(),
            name: child.name.clone(),
            parent: Some(path.to_owned()),
            parameters,
        });
    }
    Ok(out)
}
