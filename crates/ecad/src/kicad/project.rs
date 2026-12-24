use crate::Result;
use crate::kicad::Identities;
use std::collections::BTreeSet;

pub const MAX_BYTES: usize = 4 * 1024 * 1024;
pub const MAX_DEPTH: usize = 64;
pub const MAX_VALUES: usize = 200_000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Json {
    Null,
    Bool(bool),
    Number(String),
    Text(String),
    Array(Vec<Json>),
    Object(Vec<(String, Json)>),
}
impl Json {
    pub fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Self::Object(members) => members.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }
    pub fn array(&self) -> &[Json] {
        match self {
            Self::Array(items) => items,
            _ => &[],
        }
    }
    pub fn text(&self) -> Option<&str> {
        match self {
            Self::Text(t) => Some(t),
            _ => None,
        }
    }
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Self::Number(t) => t.parse().ok(),
            _ => None,
        }
    }
    pub fn set(&mut self, key: &str, value: Json) {
        if let Self::Object(members) = self {
            match members.iter_mut().find(|(k, _)| k == key) {
                Some(slot) => slot.1 = value,
                None => members.push((key.to_string(), value)),
            }
        }
    }
    pub fn string(text: impl Into<String>) -> Json {
        Json::Text(text.into())
    }
    pub fn number(text: impl Into<String>) -> Json {
        Json::Number(text.into())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SheetRef {
    pub uuid: String,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LibraryRefs {
    pub symbol_table: String,
    pub footprint_table: String,
    pub pinned_symbol: Vec<String>,
    pub pinned_footprint: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum CompanionRole {
    Project,
    Sheet,
    Board,
    CustomRules,
    LibraryTable,
    SymbolLibrary,
    FootprintLibrary,
    Excluded,
    Other,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Companion {
    pub path: String,
    pub role: CompanionRole,
    pub required: bool,
    pub included: bool,
}

pub fn excluded(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    let leaf = lower.rsplit('/').next().unwrap_or(&lower).to_string();
    leaf.ends_with(".kicad_prl")
        || leaf.ends_with("-backups")
        || leaf.ends_with(".bak")
        || leaf.ends_with("~")
        || leaf.ends_with(".lck")
        || leaf.ends_with(".tmp")
        || leaf.contains("-save")
        || leaf.contains("_autosave")
        || leaf.starts_with("_autosave")
        || leaf.ends_with(".kicad_sch-bak")
        || leaf.ends_with(".kicad_pcb-bak")
        || lower.contains("/cache/")
        || leaf == "fp-info-cache"
}

#[derive(Clone, Debug)]
pub struct ProjectFile {
    file: String,
    bytes: Vec<u8>,
    value: Json,
    pretty: bool,
    dirty: bool,
}

impl ProjectFile {
    pub fn parse(file: &str, bytes: &[u8]) -> Result<Self> {
        if bytes.len() > MAX_BYTES {
            return Err(format!(
                "{file}: {} bytes exceeds the {MAX_BYTES} byte project limit",
                bytes.len()
            ));
        }
        let text = std::str::from_utf8(bytes).map_err(|e| format!("{file}: not UTF-8 ({e})"))?;
        let mut reader = JsonReader {
            file,
            bytes: text.as_bytes(),
            pos: 0,
            values: 0,
        };
        reader.skip_space();
        let value = reader.value(1)?;
        reader.skip_space();
        if reader.pos != reader.bytes.len() {
            return Err(reader.fault(reader.pos, "trailing content after the project object"));
        }
        if !matches!(value, Json::Object(_)) {
            return Err(format!("{file}: the project root is not a JSON object"));
        }
        Ok(Self {
            file: file.to_string(),
            bytes: bytes.to_vec(),
            value,
            pretty: text.contains('\n'),
            dirty: false,
        })
    }

    pub fn blank(project: &str, root_sheet: &str) -> Self {
        let value = Json::Object(vec![
            (
                "meta".into(),
                Json::Object(vec![
                    (
                        "filename".into(),
                        Json::string(format!("{project}.kicad_pro")),
                    ),
                    ("version".into(), Json::number("1")),
                ]),
            ),
            (
                "sheets".into(),
                Json::Array(vec![Json::Array(vec![
                    Json::string(root_sheet),
                    Json::string("Root"),
                ])]),
            ),
            (
                "libraries".into(),
                Json::Object(vec![
                    ("pinned_footprint_libs".into(), Json::Array(Vec::new())),
                    ("pinned_symbol_libs".into(), Json::Array(Vec::new())),
                ]),
            ),
        ]);
        let bytes = render(&value, false);
        Self {
            file: format!("{project}.kicad_pro"),
            bytes,
            value,
            pretty: false,
            dirty: false,
        }
    }

    pub fn blank_with(project: &str, ids: &mut Identities) -> (Self, String) {
        let root = ids.next();
        (Self::blank(project, &root), root)
    }

    pub fn file(&self) -> &str {
        &self.file
    }
    pub fn value(&self) -> &Json {
        &self.value
    }
    pub fn changed(&self) -> bool {
        self.dirty
    }
    pub fn write(&self) -> Vec<u8> {
        if self.dirty {
            render(&self.value, self.pretty)
        } else {
            self.bytes.clone()
        }
    }
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    pub fn meta_filename(&self) -> Option<&str> {
        self.value.get("meta")?.get("filename")?.text()
    }
    pub fn meta_version(&self) -> Option<u32> {
        self.value
            .get("meta")?
            .get("version")?
            .as_f64()
            .map(|v| v as u32)
    }

    pub fn sheets(&self) -> Result<Vec<SheetRef>> {
        let Some(list) = self.value.get("sheets") else {
            return Ok(Vec::new());
        };
        let Json::Array(entries) = list else {
            return Err(format!("{}: \"sheets\" is not an array", self.file));
        };
        let mut out = Vec::new();
        for (i, entry) in entries.iter().enumerate() {
            let fields = entry.array();
            let (Some(uuid), Some(name)) = (
                fields.first().and_then(Json::text),
                fields.get(1).and_then(Json::text),
            ) else {
                return Err(format!(
                    "{}: sheets[{i}] is not a [uuid, name] pair",
                    self.file
                ));
            };
            if !crate::kicad::is_uuid(uuid) {
                return Err(format!(
                    "{}: sheets[{i}] identity {uuid:?} is not a UUID",
                    self.file
                ));
            }
            out.push(SheetRef {
                uuid: uuid.to_string(),
                name: name.to_string(),
            });
        }
        Ok(out)
    }

    pub fn set_sheets(&mut self, sheets: &[SheetRef]) {
        let entries = sheets
            .iter()
            .map(|s| {
                Json::Array(vec![
                    Json::string(s.uuid.clone()),
                    Json::string(s.name.clone()),
                ])
            })
            .collect();
        self.value.set("sheets", Json::Array(entries));
        self.dirty = true;
    }

    pub fn libraries(&self) -> LibraryRefs {
        let names = |key: &str| {
            self.value
                .get("libraries")
                .and_then(|l| l.get(key))
                .map(|l| {
                    l.array()
                        .iter()
                        .filter_map(Json::text)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default()
        };
        LibraryRefs {
            symbol_table: "sym-lib-table".into(),
            footprint_table: "fp-lib-table".into(),
            pinned_symbol: names("pinned_symbol_libs"),
            pinned_footprint: names("pinned_footprint_libs"),
        }
    }

    pub fn companions(
        &self,
        stem: &str,
        sheet_files: &[String],
        present: &BTreeSet<String>,
    ) -> Vec<Companion> {
        let mut out = vec![Companion {
            path: format!("{stem}.kicad_pro"),
            role: CompanionRole::Project,
            required: true,
            included: true,
        }];
        let mut sheets: Vec<String> = sheet_files.to_vec();
        if sheets.is_empty() {
            sheets.push(format!("{stem}.kicad_sch"));
        }
        sheets.sort();
        sheets.dedup();
        for sheet in sheets {
            out.push(Companion {
                path: sheet,
                role: CompanionRole::Sheet,
                required: true,
                included: true,
            });
        }
        for (name, role) in [
            (format!("{stem}.kicad_pcb"), CompanionRole::Board),
            (
                format!("{stem}.{}", crate::kicad::rules::RULES_EXTENSION),
                CompanionRole::CustomRules,
            ),
        ] {
            let exists = present.contains(&name);
            out.push(Companion {
                path: name,
                role,
                required: false,
                included: exists,
            });
        }
        let refs = self.libraries();
        for name in [refs.symbol_table, refs.footprint_table] {
            let exists = present.contains(&name);
            out.push(Companion {
                path: name,
                role: CompanionRole::LibraryTable,
                required: false,
                included: exists,
            });
        }
        for name in present {
            if out.iter().any(|c| c.path == *name) {
                continue;
            }
            let role = match () {
                _ if name.ends_with(".kicad_sym") => CompanionRole::SymbolLibrary,
                _ if name.ends_with(".kicad_mod") => CompanionRole::FootprintLibrary,
                _ if excluded(name) => CompanionRole::Excluded,
                _ if name.ends_with(".kicad_sch") => CompanionRole::Sheet,
                _ => CompanionRole::Other,
            };
            out.push(Companion {
                path: name.clone(),
                role,
                required: false,
                included: role != CompanionRole::Excluded,
            });
        }
        out
    }

    pub fn set(&mut self, path: &[&str], value: Json) -> Result<()> {
        if path.is_empty() {
            return Err(format!("{}: empty project key path", self.file));
        }
        fn place(node: &mut Json, path: &[&str], value: Json, file: &str) -> Result<()> {
            let Json::Object(members) = node else {
                return Err(format!("{file}: {:?} is not an object", path[0]));
            };
            if path.len() == 1 {
                match members.iter_mut().find(|(k, _)| k == path[0]) {
                    Some(slot) => slot.1 = value,
                    None => members.push((path[0].to_string(), value)),
                }
                return Ok(());
            }
            if !members.iter().any(|(k, _)| k == path[0]) {
                members.push((path[0].to_string(), Json::Object(Vec::new())));
            }
            let slot = members
                .iter_mut()
                .find(|(k, _)| k == path[0])
                .map(|(_, v)| v)
                .ok_or_else(|| format!("{file}: cannot place {:?}", path[0]))?;
            place(slot, &path[1..], value, file)
        }
        place(&mut self.value, path, value, &self.file)?;
        self.dirty = true;
        Ok(())
    }
}

pub fn render(value: &Json, pretty: bool) -> Vec<u8> {
    let mut out = String::new();
    render_into(value, pretty, 0, &mut out);
    out.into_bytes()
}
fn render_into(value: &Json, pretty: bool, depth: usize, out: &mut String) {
    let pad = |n: usize, out: &mut String| {
        if pretty {
            out.push('\n');
            for _ in 0..n {
                out.push_str("  ");
            }
        }
    };
    match value {
        Json::Null => out.push_str("null"),
        Json::Bool(true) => out.push_str("true"),
        Json::Bool(false) => out.push_str("false"),
        Json::Number(text) => out.push_str(text),
        Json::Text(text) => render_string(text, out),
        Json::Array(items) => {
            if items.is_empty() {
                out.push_str("[]");
                return;
            }
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                pad(depth + 1, out);
                render_into(item, pretty, depth + 1, out);
            }
            pad(depth, out);
            out.push(']');
        }
        Json::Object(members) => {
            if members.is_empty() {
                out.push_str("{}");
                return;
            }
            out.push('{');
            for (i, (key, item)) in members.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                pad(depth + 1, out);
                render_string(key, out);
                out.push(':');
                if pretty {
                    out.push(' ');
                }
                render_into(item, pretty, depth + 1, out);
            }
            pad(depth, out);
            out.push('}');
        }
    }
}
fn render_string(text: &str, out: &mut String) {
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            other => out.push(other),
        }
    }
    out.push('"');
}

struct JsonReader<'a> {
    file: &'a str,
    bytes: &'a [u8],
    pos: usize,
    values: usize,
}
impl JsonReader<'_> {
    fn fault(&self, offset: usize, why: &str) -> String {
        let line = 1 + self.bytes[..offset.min(self.bytes.len())]
            .iter()
            .filter(|b| **b == b'\n')
            .count();
        format!("{}:{line}: byte {offset}: {why}", self.file)
    }
    fn skip_space(&mut self) {
        while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_whitespace() {
            self.pos += 1;
        }
    }
    fn literal(&mut self, word: &str) -> Result<()> {
        if self.bytes[self.pos..].starts_with(word.as_bytes()) {
            self.pos += word.len();
            Ok(())
        } else {
            Err(self.fault(self.pos, &format!("expected {word}")))
        }
    }
    fn value(&mut self, depth: usize) -> Result<Json> {
        if depth > MAX_DEPTH {
            return Err(self.fault(self.pos, "JSON nesting depth limit reached"));
        }
        self.values += 1;
        if self.values > MAX_VALUES {
            return Err(self.fault(self.pos, "JSON value count limit reached"));
        }
        let Some(&first) = self.bytes.get(self.pos) else {
            return Err(self.fault(self.pos, "expected a value, found end of input"));
        };
        match first {
            b'n' => {
                self.literal("null")?;
                Ok(Json::Null)
            }
            b't' => {
                self.literal("true")?;
                Ok(Json::Bool(true))
            }
            b'f' => {
                self.literal("false")?;
                Ok(Json::Bool(false))
            }
            b'"' => Ok(Json::Text(self.string()?)),
            b'[' => {
                let open = self.pos;
                self.pos += 1;
                let mut items = Vec::new();
                self.skip_space();
                if self.bytes.get(self.pos) == Some(&b']') {
                    self.pos += 1;
                    return Ok(Json::Array(items));
                }
                loop {
                    self.skip_space();
                    items.push(self.value(depth + 1)?);
                    self.skip_space();
                    match self.bytes.get(self.pos) {
                        Some(b',') => self.pos += 1,
                        Some(b']') => {
                            self.pos += 1;
                            break;
                        }
                        None => return Err(self.fault(open, "unterminated array")),
                        Some(_) => return Err(self.fault(self.pos, "expected , or ] in array")),
                    }
                }
                Ok(Json::Array(items))
            }
            b'{' => {
                let open = self.pos;
                self.pos += 1;
                let mut members: Vec<(String, Json)> = Vec::new();
                self.skip_space();
                if self.bytes.get(self.pos) == Some(&b'}') {
                    self.pos += 1;
                    return Ok(Json::Object(members));
                }
                loop {
                    self.skip_space();
                    let at = self.pos;
                    let key = self.string()?;
                    if members.iter().any(|(k, _)| *k == key) {
                        return Err(self.fault(at, &format!("duplicate project key {key:?}")));
                    }
                    self.skip_space();
                    if self.bytes.get(self.pos) != Some(&b':') {
                        return Err(self.fault(self.pos, "expected : after an object key"));
                    }
                    self.pos += 1;
                    self.skip_space();
                    let value = self.value(depth + 1)?;
                    members.push((key, value));
                    self.skip_space();
                    match self.bytes.get(self.pos) {
                        Some(b',') => self.pos += 1,
                        Some(b'}') => {
                            self.pos += 1;
                            break;
                        }
                        None => return Err(self.fault(open, "unterminated object")),
                        Some(_) => return Err(self.fault(self.pos, "expected , or } in object")),
                    }
                }
                Ok(Json::Object(members))
            }
            b'-' | b'0'..=b'9' => {
                let start = self.pos;
                if self.bytes.get(self.pos) == Some(&b'-') {
                    self.pos += 1;
                }
                while self.bytes.get(self.pos).is_some_and(|c| {
                    c.is_ascii_digit() || matches!(c, b'.' | b'e' | b'E' | b'+' | b'-')
                }) {
                    self.pos += 1;
                }
                let text = std::str::from_utf8(&self.bytes[start..self.pos])
                    .map_err(|_| self.fault(start, "malformed number"))?;
                if text.parse::<f64>().is_err() {
                    return Err(self.fault(start, &format!("malformed number {text:?}")));
                }
                Ok(Json::Number(text.to_string()))
            }
            other => Err(self.fault(
                self.pos,
                &format!("unexpected byte {:?} where a value starts", other as char),
            )),
        }
    }
    fn string(&mut self) -> Result<String> {
        let start = self.pos;
        if self.bytes.get(self.pos) != Some(&b'"') {
            return Err(self.fault(self.pos, "expected a quoted string"));
        }
        self.pos += 1;
        let mut text = String::new();
        loop {
            let Some(&c) = self.bytes.get(self.pos) else {
                return Err(self.fault(start, "unterminated string"));
            };
            self.pos += 1;
            match c {
                b'"' => break,
                b'\\' => {
                    let Some(&esc) = self.bytes.get(self.pos) else {
                        return Err(self.fault(self.pos, "unterminated escape"));
                    };
                    self.pos += 1;
                    match esc {
                        b'"' => text.push('"'),
                        b'\\' => text.push('\\'),
                        b'/' => text.push('/'),
                        b'b' => text.push('\u{8}'),
                        b'f' => text.push('\u{c}'),
                        b'n' => text.push('\n'),
                        b'r' => text.push('\r'),
                        b't' => text.push('\t'),
                        b'u' => {
                            let hex = self
                                .bytes
                                .get(self.pos..self.pos + 4)
                                .ok_or_else(|| self.fault(self.pos, "truncated \\u escape"))?;
                            let hex = std::str::from_utf8(hex)
                                .map_err(|_| self.fault(self.pos, "malformed \\u escape"))?;
                            let code = u32::from_str_radix(hex, 16)
                                .map_err(|_| self.fault(self.pos, "malformed \\u escape"))?;
                            self.pos += 4;
                            text.push(char::from_u32(code).unwrap_or('\u{fffd}'));
                        }
                        other => {
                            return Err(self.fault(
                                self.pos - 1,
                                &format!("unsupported escape \\{}", other as char),
                            ));
                        }
                    }
                }
                _ => {
                    let lead = self.pos - 1;
                    let extra = match c {
                        0x00..=0x7f => 0,
                        0xc0..=0xdf => 1,
                        0xe0..=0xef => 2,
                        0xf0..=0xf7 => 3,
                        _ => return Err(self.fault(lead, "malformed UTF-8 in string")),
                    };
                    self.pos += extra;
                    let slice = self
                        .bytes
                        .get(lead..self.pos)
                        .ok_or_else(|| self.fault(lead, "truncated UTF-8 in string"))?;
                    text.push_str(
                        std::str::from_utf8(slice)
                            .map_err(|_| self.fault(lead, "malformed UTF-8 in string"))?,
                    );
                }
            }
            if text.len() > MAX_BYTES {
                return Err(self.fault(start, "string length limit reached"));
            }
        }
        Ok(text)
    }
}
