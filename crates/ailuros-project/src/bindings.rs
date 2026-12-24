use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::Error;

pub const SCHEMA: &str = "lince.hardware-bindings/1";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Binding {
    pub schema: String,
    pub occurrence: String,
    pub port: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sheet_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub symbol_uuid: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pin: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub board: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub footprint_uuid: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pad_uuids: Vec<String>,
}

impl Binding {
    pub fn new(occurrence: &str, port: &str) -> Binding {
        Binding {
            schema: SCHEMA.to_string(),
            occurrence: occurrence.to_string(),
            port: port.to_string(),
            sheet_path: None,
            symbol_uuid: None,
            pin: None,
            board: None,
            footprint_uuid: None,
            pad_uuids: Vec::new(),
        }
    }

    pub fn key(&self) -> (String, String) {
        (self.occurrence.clone(), self.port.clone())
    }

    pub fn has_sheet(&self) -> bool {
        self.sheet_path.is_some() && self.symbol_uuid.is_some() && self.pin.is_some()
    }

    pub(crate) fn flatten_path(&mut self, root: &str) {
        let Some(path) = self.sheet_path.as_deref() else { return };
        if let Some(tail) = path.strip_prefix('/').and_then(|s| s.strip_prefix(root)) {
            if tail.is_empty() {
                self.sheet_path = Some("/".into());
            } else if tail.starts_with('/') {
                self.sheet_path = Some(tail.to_owned());
            }
        }
    }

    pub fn sheet_pin(&self) -> Option<lince_ecad::kicad::sheet::PinId> {
        Some(lince_ecad::kicad::sheet::PinId {
            path: self.sheet_path.clone()?,
            symbol: self.symbol_uuid.clone()?,
            number: self.pin.clone()?,
        })
    }

    pub fn signal(&self, scene: &lince_scene::doc::Document) -> bool {
        use lince_scene::doc::{self, DefinitionKind, PortKind};
        let Some(slot) = doc::keyed(scene, &self.occurrence) else { return false };
        let Some(definition) = scene.definitions.get(&scene.placements[&slot].definition) else { return false };
        matches!(&definition.kind, DefinitionKind::Device { interface }
            if interface.ports.iter().any(|p| p.name.as_ref() == self.port.as_str()
                && matches!(p.kind, PortKind::Signal(_))))
    }

    pub fn belongs_to(&self, part: &lince_ecad::kicad::circuit::SheetPart) -> bool {
        part.pins.values().any(|pin| {
            self.sheet_path.as_ref() == Some(&pin.path)
                && self.symbol_uuid.as_ref() == Some(&pin.symbol)
        })
    }

    pub fn has_layout(&self) -> bool {
        self.board.is_some() && self.footprint_uuid.is_some() && !self.pad_uuids.is_empty()
    }

    pub fn validate(&self) -> Result<(), Error> {
        if self.schema != SCHEMA {
            return Err(Error::Unsupported {
                what: self.schema.clone(),
                reason: format!("expected {SCHEMA}"),
            });
        }
        if self.occurrence.trim().is_empty() || self.port.trim().is_empty() {
            return Err(Error::Refused(
                "a binding needs a non-empty occurrence and port".to_string(),
            ));
        }
        let sheet = [
            self.sheet_path.is_some(),
            self.symbol_uuid.is_some(),
            self.pin.is_some(),
        ];
        if sheet.iter().any(|v| *v) && !sheet.iter().all(|v| *v) {
            return Err(Error::Refused(format!(
                "{}.{}: a sheet binding needs sheet_path, symbol_uuid and pin together",
                self.occurrence, self.port
            )));
        }
        let layout = [
            self.board.is_some(),
            self.footprint_uuid.is_some(),
            !self.pad_uuids.is_empty(),
        ];
        if layout.iter().any(|v| *v) && !layout.iter().all(|v| *v) {
            return Err(Error::Refused(format!(
                "{}.{}: a layout binding needs board, footprint_uuid and pad_uuids together",
                self.occurrence, self.port
            )));
        }
        if self.pad_uuids.iter().collect::<BTreeSet<_>>().len() != self.pad_uuids.len() {
            return Err(Error::Refused(format!(
                "{}.{}: a pad is listed twice",
                self.occurrence, self.port
            )));
        }
        Ok(())
    }

    pub fn write(&self) -> Vec<u8> {
        let mut out = String::from("{\n");
        let mut members: Vec<String> = vec![
            member("schema", &quoted(&self.schema)),
            member("occurrence", &quoted(&self.occurrence)),
            member("port", &quoted(&self.port)),
        ];
        for (name, value) in [
            ("sheet_path", &self.sheet_path),
            ("symbol_uuid", &self.symbol_uuid),
            ("pin", &self.pin),
            ("board", &self.board),
            ("footprint_uuid", &self.footprint_uuid),
        ] {
            if let Some(text) = value {
                members.push(member(name, &quoted(text)));
            }
        }
        if !self.pad_uuids.is_empty() {
            let pads: Vec<String> = self.pad_uuids.iter().map(|p| quoted(p)).collect();
            members.push(member("pad_uuids", &format!("[{}]", pads.join(", "))));
        }
        out.push_str(&members.join(",\n"));
        out.push_str("\n}\n");
        out.into_bytes()
    }

    pub fn read(bytes: &[u8]) -> Result<Binding, Error> {
        let binding: Binding = serde_json::from_slice(bytes)
            .map_err(|e| Error::Package(format!("binding record: {e}")))?;
        binding.validate()?;
        Ok(binding)
    }
}

fn member(name: &str, value: &str) -> String {
    format!("  \"{name}\": {value}")
}

fn quoted(text: &str) -> String {
    serde_json::Value::String(text.to_string()).to_string()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Requirement {
    Resolved { occurrence: String, port: String },
    ExplicitRebinding { symbol_uuid: String, reason: String },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change {
    Define { occurrence: String, port: String },
    Rename {
        occurrence: String,
        from: String,
        to: String,
    },
    Bind {
        occurrence: String,
        port: String,
        to: Association,
    },
    Unbind {
        occurrence: String,
        port: String,
        what: Side,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Association {
    Sheet {
        sheet_path: String,
        symbol_uuid: String,
        pin: String,
    },
    Layout {
        board: String,
        footprint_uuid: String,
        pad_uuids: Vec<String>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Sheet,
    Layout,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Bindings {
    records: BTreeMap<(String, String), Binding>,
    renames: Vec<(String, String)>,
}

impl Bindings {
    pub fn new() -> Bindings {
        Bindings::default()
    }

    pub fn records(&self) -> impl Iterator<Item = &Binding> {
        self.records.values()
    }

    pub fn len(&self) -> usize {
        self.records.len()
    }

    pub fn is_empty(&self) -> bool {
        self.records.is_empty()
    }

    pub fn get(&self, occurrence: &str, port: &str) -> Option<&Binding> {
        self.records
            .get(&(occurrence.to_string(), port.to_string()))
    }

    pub fn insert(&mut self, binding: Binding) -> Result<(), Error> {
        binding.validate()?;
        let key = binding.key();
        if let Some(existing) = self.records.get(&key) {
            return Err(Error::Refused(if *existing == binding {
                format!("{}.{}: duplicate binding record", key.0, key.1)
            } else {
                format!(
                    "{}.{}: conflicting binding; this pair already resolves elsewhere",
                    key.0, key.1
                )
            }));
        }
        self.records.insert(key, binding);
        Ok(())
    }

    pub fn apply(&mut self, change: &Change) -> Result<(), Error> {
        match change {
            Change::Define { occurrence, port } => self.insert(Binding::new(occurrence, port)),
            Change::Rename {
                occurrence,
                from,
                to,
            } => {
                let key = (occurrence.clone(), from.clone());
                let target = (occurrence.clone(), to.clone());
                if self.records.contains_key(&target) {
                    return Err(Error::Refused(format!(
                        "{occurrence}.{to}: that port name is taken"
                    )));
                }
                let mut record = self
                    .records
                    .remove(&key)
                    .ok_or_else(|| Error::Refused(format!("no binding for {occurrence}.{from}")))?;
                record.port.clone_from(to);
                self.records.insert(target, record);
                self.renames.push((from.clone(), to.clone()));
                Ok(())
            }
            Change::Bind {
                occurrence,
                port,
                to,
            } => {
                let key = (occurrence.clone(), port.clone());
                let record = self
                    .records
                    .get_mut(&key)
                    .ok_or_else(|| Error::Refused(format!("no binding for {occurrence}.{port}")))?;
                match to {
                    Association::Sheet {
                        sheet_path,
                        symbol_uuid,
                        pin,
                    } => {
                        if record.has_sheet() {
                            return Err(Error::Refused(format!(
                                "{occurrence}.{port}: already bound to a symbol; unbind first"
                            )));
                        }
                        record.sheet_path = Some(sheet_path.clone());
                        record.symbol_uuid = Some(symbol_uuid.clone());
                        record.pin = Some(pin.clone());
                    }
                    Association::Layout {
                        board,
                        footprint_uuid,
                        pad_uuids,
                    } => {
                        if record.has_layout() {
                            return Err(Error::Refused(format!(
                                "{occurrence}.{port}: already bound to a pad; unbind first"
                            )));
                        }
                        record.board = Some(board.clone());
                        record.footprint_uuid = Some(footprint_uuid.clone());
                        record.pad_uuids.clone_from(pad_uuids);
                    }
                }
                record.validate()
            }
            Change::Unbind {
                occurrence,
                port,
                what,
            } => {
                let key = (occurrence.clone(), port.clone());
                let record = self
                    .records
                    .get_mut(&key)
                    .ok_or_else(|| Error::Refused(format!("no binding for {occurrence}.{port}")))?;
                match what {
                    Side::Sheet => {
                        if !record.has_sheet() {
                            return Err(Error::Refused(format!(
                                "{occurrence}.{port}: no sheet binding to clear"
                            )));
                        }
                        record.sheet_path = None;
                        record.symbol_uuid = None;
                        record.pin = None;
                    }
                    Side::Layout => {
                        if !record.has_layout() {
                            return Err(Error::Refused(format!(
                                "{occurrence}.{port}: no layout binding to clear"
                            )));
                        }
                        record.board = None;
                        record.footprint_uuid = None;
                        record.pad_uuids.clear();
                    }
                }
                Ok(())
            }
        }
    }

    pub fn read_one(bytes: &[u8]) -> Result<Bindings, Error> {
        let mut set = Bindings::new();
        set.insert(Binding::read(bytes)?)?;
        Ok(set)
    }

    pub fn write_one(&self) -> Result<Vec<u8>, Error> {
        let mut records = self.records.values();
        match (records.next(), records.next()) {
            (Some(single), None) => Ok(single.write()),
            (None, _) => Err(Error::Refused(
                "assembly/bindings.json holds exactly one record; none is held".to_string(),
            )),
            (Some(_), Some(_)) => Err(Error::Refused(format!(
                "assembly/bindings.json holds exactly one record; {} are held, write \
                 assembly/bindings/ instead",
                self.records.len()
            ))),
        }
    }

    pub fn read_dir(files: &BTreeMap<String, Vec<u8>>) -> Result<Bindings, Error> {
        let mut set = Bindings::new();
        for (path, bytes) in files {
            let binding = Binding::read(bytes)
                .map_err(|e| Error::Package(format!("{path}: {}", describe(&e))))?;
            set.insert(binding)
                .map_err(|e| Error::Package(format!("{path}: {}", describe(&e))))?;
        }
        Ok(set)
    }

    pub fn write_dir(&self) -> BTreeMap<String, Vec<u8>> {
        self.records
            .values()
            .map(|b| (format!("{}.{}.json", b.occurrence, b.port), b.write()))
            .collect()
    }

    pub fn rename_reference(&mut self, from: &str, to: &str) -> Vec<String> {
        if from.trim().is_empty() || to.trim().is_empty() || from == to {
            return Vec::new();
        }
        self.renames.push((from.to_string(), to.to_string()));
        self.records
            .values()
            .filter(|b| b.symbol_uuid.is_some())
            .map(|b| format!("{}.{}", b.occurrence, b.port))
            .collect()
    }

    pub fn renames(&self) -> &[(String, String)] {
        &self.renames
    }

    pub fn recreated(&self, symbol_uuid: &str) -> Requirement {
        match self
            .records
            .values()
            .find(|b| b.symbol_uuid.as_deref() == Some(symbol_uuid))
        {
            Some(b) => Requirement::Resolved {
                occurrence: b.occurrence.clone(),
                port: b.port.clone(),
            },
            None => Requirement::ExplicitRebinding {
                symbol_uuid: symbol_uuid.to_string(),
                reason: "no binding names this symbol UUID; a recreated symbol with the old \
                         reference label is a different object and must be bound again"
                    .to_string(),
            },
        }
    }

    pub fn unresolved(&self) -> Vec<(String, &'static str)> {
        let mut out = Vec::new();
        for b in self.records.values() {
            let key = format!("{}.{}", b.occurrence, b.port);
            if !b.has_sheet() {
                out.push((key.clone(), "sheet"));
            }
            if !b.has_layout() {
                out.push((key, "board"));
            }
        }
        out
    }
}

fn describe(error: &Error) -> String {
    match error {
        Error::Package(text) | Error::Refused(text) | Error::Io(text) => text.clone(),
        Error::Unsupported { what, reason } => format!("{what}: {reason}"),
        other => format!("{other:?}"),
    }
}

pub const ONE_PATH: &str = "assembly/bindings.json";
pub const DIR_PATH: &str = "assembly/bindings/";

pub fn writer(
    edit: &crate::session::Edit,
    staged: &BTreeMap<String, crate::session::Staged>,
) -> Result<BTreeMap<String, Vec<u8>>, Error> {
    use crate::session::Edit;
    fn collect<'a>(edit: &'a Edit, out: &mut Vec<&'a Change>) {
        match edit {
            Edit::Binding(change) => out.push(change),
            Edit::Batch(each) => {
                for one in each {
                    collect(one, out);
                }
            }
            _ => {}
        }
    }
    let mut changes = Vec::new();
    collect(edit, &mut changes);
    if changes.is_empty() {
        return Ok(BTreeMap::new());
    }
    let (mut set, mut held) = project_records(staged)?;
    let mut touched: BTreeSet<(String, String)> = BTreeSet::new();
    for change in changes {
        set.apply(change)?;
        match change {
            Change::Define { occurrence, port } => {
                let path = if held.is_empty() {
                    ONE_PATH.to_owned()
                } else {
                    record_path(occurrence, port, |path| {
                        staged.contains_key(path) || held.values().any(|p| p == path)
                    })
                };
                let key = (occurrence.clone(), port.clone());
                held.insert(key.clone(), path);
                touched.insert(key);
            }
            Change::Rename {
                occurrence,
                from,
                to,
            } => {
                let old = (occurrence.clone(), from.clone());
                let new = (occurrence.clone(), to.clone());
                if let Some(path) = held.remove(&old) {
                    held.insert(new.clone(), path);
                }
                touched.remove(&old);
                touched.insert(new);
            }
            Change::Bind { occurrence, port, .. } | Change::Unbind { occurrence, port, .. } => {
                touched.insert((occurrence.clone(), port.clone()));
            }
        }
    }
    let mut out = BTreeMap::new();
    for key in touched {
        if let (Some(record), Some(path)) = (set.get(&key.0, &key.1), held.get(&key)) {
            out.insert(path.clone(), record.write());
        }
    }
    Ok(out)
}

pub fn of_project(staged: &BTreeMap<String, crate::session::Staged>) -> Result<Bindings, Error> {
    project_records(staged).map(|(set, _)| set)
}

pub fn for_sheet(session: &crate::session::Session) -> Result<Bindings, Error> {
    let mut bindings = of_project(session.sources())?;
    if !bindings.records().any(|b| b.sheet_path.as_deref().is_some_and(|p| p != "/")) {
        return Ok(bindings);
    }
    if let Ok(sheet) = session.project_sheet()
        && let Some(root) = sheet.at("/")
    {
        for record in bindings.records.values_mut() {
            record.flatten_path(root.uuid());
        }
    }
    Ok(bindings)
}

pub(crate) fn project_records(
    staged: &BTreeMap<String, crate::session::Staged>,
) -> Result<(Bindings, BTreeMap<(String, String), String>), Error> {
    let single = staged.get(ONE_PATH).filter(|one| {
        serde_json::from_slice::<serde_json::Value>(&one.bytes)
            .ok()
            .and_then(|value| value.get("schema").cloned())
            == Some(serde_json::Value::from(SCHEMA))
    });
    let mut files: Vec<(&str, &[u8])> = Vec::new();
    if let Some(one) = single {
        files.push((ONE_PATH, one.bytes.as_slice()));
    }
    files.extend(
        staged
            .iter()
            .filter(|(path, _)| path.starts_with(DIR_PATH))
            .map(|(path, one)| (path.as_str(), one.bytes.as_slice())),
    );
    let mut set = Bindings::new();
    let mut held: BTreeMap<(String, String), String> = BTreeMap::new();
    for (path, bytes) in files {
        let binding = Binding::read(bytes)
            .map_err(|e| Error::Package(format!("{path}: {}", describe(&e))))?;
        held.insert(binding.key(), path.to_owned());
        set.insert(binding)
            .map_err(|e| Error::Package(format!("{path}: {}", describe(&e))))?;
    }
    Ok((set, held))
}

pub fn record_path(occurrence: &str, port: &str, taken: impl Fn(&str) -> bool) -> String {
    fn plain(text: &str) -> String {
        text.chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                    c
                } else {
                    '_'
                }
            })
            .collect()
    }
    let stem = format!("{DIR_PATH}{}.{}", plain(occurrence), plain(port));
    let first = format!("{stem}.json");
    if !taken(&first) {
        return first;
    }
    (2_u32..)
        .map(|n| format!("{stem}-{n}.json"))
        .find(|path| !taken(path))
        .unwrap_or(first)
}
