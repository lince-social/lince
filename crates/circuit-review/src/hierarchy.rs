use std::collections::BTreeMap;

use lince_ailuros_project::session::sha256_hex;
use lince_ecad::kicad::project::{Json, ProjectFile};
use lince_ecad::kicad::sheet::{MAX_SHEET_DEPTH, SheetFile, SheetGraph, SymbolInstance, flatten};
use lince_ecad::kicad::symbol::Symbol;

pub const MAX_INSTANCES: usize = 1_024;

pub const ROOT: &str = "/";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Instance {
    pub path: String,
    pub file: String,
    pub name: String,
    pub parent: Option<String>,
    pub parameters: BTreeMap<String, String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Occurrence {
    pub file: String,
    pub reference: String,
    pub pins: Vec<String>,
}

pub struct Hierarchy {
    dir: String,
    root: String,
    files: BTreeMap<String, SheetFile>,
    pub graph: SheetGraph,
    instances: BTreeMap<String, Instance>,
    occurrences: BTreeMap<(String, String), Occurrence>,
    variables: BTreeMap<String, String>,
    project: Option<String>,
    digest: String,
}

impl Hierarchy {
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

    pub fn root_path(&self) -> String {
        format!("{}{}", self.dir, self.root)
    }

    pub fn package(&self, name: &str) -> String {
        format!("{}{name}", self.dir)
    }

    pub fn digest(&self) -> &str {
        &self.digest
    }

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

    pub fn placements(&self, file: &str) -> usize {
        self.instances.values().filter(|i| i.file == file).count()
    }

    pub fn occurrences(&self) -> impl Iterator<Item = (&(String, String), &Occurrence)> {
        self.occurrences.iter()
    }

    pub fn occurrence(&self, path: &str, symbol: &str) -> Option<&Occurrence> {
        self.occurrences.get(&(path.to_owned(), symbol.to_owned()))
    }

    pub fn symbol(&self, path: &str, uuid: &str) -> Option<&SymbolInstance> {
        let occurrence = self.occurrence(path, uuid)?;
        self.files.get(&occurrence.file)?.symbol_by_uuid(uuid)
    }

    pub fn library(&self, path: &str, uuid: &str) -> Option<&Symbol> {
        let occurrence = self.occurrence(path, uuid)?;
        let file = self.files.get(&occurrence.file)?;
        let lib_id = &file.symbol_by_uuid(uuid)?.lib_id;
        file.lib_symbols().iter().find(|s| &s.name == lib_id)
    }

    pub fn by_reference(&self, reference: &str) -> Vec<(String, String)> {
        self.occurrences
            .iter()
            .filter(|(_, o)| o.reference == reference)
            .map(|(key, _)| key.clone())
            .collect()
    }

    pub fn paths_of(&self, uuid: &str) -> Vec<String> {
        self.occurrences
            .keys()
            .filter(|(_, symbol)| symbol == uuid)
            .map(|(path, _)| path.clone())
            .collect()
    }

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
