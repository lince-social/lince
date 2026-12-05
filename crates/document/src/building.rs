//! Bounded IFC4 STEP identity/quantity exchange and BCF viewpoint selection.
//! Geometry is opaque and all original STEP bytes are retained for re-export.
use quick_xml::{Reader, events::Event};
use std::collections::{BTreeMap, BTreeSet};

const BYTES: usize = 8 * 1024 * 1024;
const ENTITIES: usize = 65_536;
#[derive(Debug, Clone)]
pub struct Element {
    pub step: u32,
    pub guid: String,
    pub class: String,
    pub name: String,
}
#[derive(Debug, Clone)]
pub struct Quantity {
    pub step: u32,
    pub kind: String,
    pub name: String,
    pub value: f64,
    pub unit: Option<u32>,
}
#[derive(Debug)]
pub struct Exchange {
    source: String,
    pub elements: BTreeMap<String, Element>,
    pub quantities: BTreeMap<u32, Quantity>,
    pub relationships: BTreeMap<u32, Vec<u32>>,
    pub units: BTreeMap<u32, String>,
    pub unsupported: Vec<(u32, String)>,
}
/// Split STEP syntax at a separator outside quoted strings and parenthesized lists.
fn split(s: &str, sep: u8) -> Result<Vec<&str>, String> {
    let bytes = s.as_bytes();
    let (mut i, mut start, mut depth, mut quoted) = (0, 0, 0usize, false);
    let mut out = Vec::new();
    while i < bytes.len() {
        let c = bytes[i];
        if c == b'\'' {
            if quoted && bytes.get(i + 1) == Some(&b'\'') {
                i += 2;
                continue;
            }
            quoted = !quoted;
        } else if !quoted {
            match c {
                b'(' => {
                    depth += 1;
                    if depth > 64 {
                        return Err("STEP nesting limit".into());
                    }
                }
                b')' => depth = depth.checked_sub(1).ok_or("Unexpected closing list")?,
                c if c == sep && depth == 0 => {
                    if out.len() > ENTITIES {
                        return Err("STEP field limit".into());
                    }
                    out.push(s[start..i].trim());
                    start = i + 1;
                }
                _ => {}
            }
        }
        i += 1;
    }
    if quoted || depth != 0 {
        return Err("Unclosed STEP string or list".into());
    }
    out.push(s[start..].trim());
    Ok(out)
}
fn string(s: &str) -> Result<String, String> {
    Ok(s.strip_prefix('\'')
        .and_then(|s| s.strip_suffix('\''))
        .ok_or("Expected a STEP string")?
        .replace("''", "'"))
}
fn reference(s: &str) -> Result<u32, String> {
    s.trim()
        .strip_prefix('#')
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| "Expected a STEP reference".into())
}
fn refs(s: &str) -> Result<Vec<u32>, String> {
    let s = s
        .strip_prefix('(')
        .and_then(|s| s.strip_suffix(')'))
        .ok_or("Expected a reference list")?;
    if s.trim().is_empty() {
        return Ok(vec![]);
    }
    split(s, b',')?.into_iter().map(reference).collect()
}
impl Exchange {
    pub fn read(source: &str) -> Result<Self, String> {
        if source.len() > BYTES {
            return Err("IFC byte limit".into());
        }
        let mut out = Self {
            source: source.into(),
            elements: BTreeMap::new(),
            quantities: BTreeMap::new(),
            relationships: BTreeMap::new(),
            units: BTreeMap::new(),
            unsupported: Vec::new(),
        };
        let mut seen = BTreeSet::new();
        let mut data = false;
        let mut ended = false;
        let mut pending = Vec::new();
        let mut sets = BTreeMap::new();
        for row in split(source, b';')? {
            if row == "DATA" {
                data = true;
                continue;
            }
            if data && row == "ENDSEC" {
                ended = true;
                break;
            }
            if !data {
                continue;
            }
            let (id, body) = row.split_once('=').ok_or("Invalid STEP entity")?;
            let id = reference(id.trim())?;
            if !seen.insert(id) || seen.len() > ENTITIES {
                return Err("Duplicate entity or entity limit".into());
            }
            let (class, body) = body
                .trim()
                .split_once('(')
                .ok_or("Missing entity arguments")?;
            let fields = split(
                body.strip_suffix(')').ok_or("Invalid entity arguments")?,
                b',',
            )?;
            let field = |i: usize| fields.get(i).copied().ok_or("Missing IFC attribute");
            match class {
                "IFCWALL"
                | "IFCWALLSTANDARDCASE"
                | "IFCSPACE"
                | "IFCOPENINGELEMENT"
                | "IFCSLAB"
                | "IFCBEAM" => {
                    let guid = string(field(0)?)?;
                    let name = if field(2)? == "$" {
                        String::new()
                    } else {
                        string(field(2)?)?
                    };
                    let el = Element {
                        step: id,
                        guid: guid.clone(),
                        class: class.into(),
                        name,
                    };
                    if out.elements.insert(guid, el).is_some() {
                        return Err("Duplicate IFC GlobalId".into());
                    }
                }
                "IFCQUANTITYLENGTH" | "IFCQUANTITYAREA" | "IFCQUANTITYVOLUME"
                | "IFCQUANTITYCOUNT" => {
                    let value = field(3)?.parse::<f64>().map_err(|_| "Invalid quantity")?;
                    if !value.is_finite() {
                        return Err("Non-finite IFC quantity".into());
                    }
                    out.quantities.insert(
                        id,
                        Quantity {
                            step: id,
                            kind: class.into(),
                            name: string(field(0)?)?,
                            value,
                            unit: if field(2)? == "$" {
                                None
                            } else {
                                Some(reference(field(2)?)?)
                            },
                        },
                    );
                }
                "IFCSIUNIT" => {
                    out.units.insert(id, body.trim_end_matches(')').into());
                }
                "IFCELEMENTQUANTITY" => {
                    sets.insert(id, refs(field(5)?)?);
                }
                "IFCRELDEFINESBYPROPERTIES" => {
                    pending.push((refs(field(4)?)?, reference(field(5)?)?));
                }
                _ => out.unsupported.push((id, class.into())),
            }
        }
        if !ended {
            return Err("Missing IFC DATA section terminator".into());
        }
        for (objects, set) in pending {
            if let Some(q) = sets.get(&set) {
                for object in objects {
                    let dest = out.relationships.entry(object).or_default();
                    dest.extend(
                        q.iter()
                            .filter(|id| out.quantities.contains_key(id))
                            .copied(),
                    );
                }
            }
        }
        Ok(out)
    }
    pub fn write_ifc(&self) -> &str {
        &self.source
    }
    /// Resolve only explicitly selected components in a BCF visualization file.
    pub fn selected(&self, viewpoint: &str) -> Result<Vec<&Element>, String> {
        if viewpoint.len() > BYTES {
            return Err("BCF byte limit".into());
        }
        let mut reader = Reader::from_str(viewpoint);
        let mut path = Vec::new();
        let mut found = BTreeSet::new();
        loop {
            match reader.read_event().map_err(|e| e.to_string())? {
                Event::Start(e) | Event::Empty(e) if e.local_name().as_ref() == b"Component" => {
                    if path.ends_with(&[b"Components".to_vec(), b"Selection".to_vec()]) {
                        let attr = e
                            .try_get_attribute("IfcGuid")
                            .map_err(|e| e.to_string())?
                            .ok_or("Missing IfcGuid")?;
                        let guid =
                            std::str::from_utf8(&attr.value).map_err(|_| "Invalid IfcGuid")?;
                        if !self.elements.contains_key(guid) {
                            return Err(format!("Unresolved IFC GlobalId {guid}"));
                        }
                        found.insert(guid.to_string());
                    }
                }
                Event::Start(e) => {
                    if path.len() >= 64 {
                        return Err("BCF nesting limit".into());
                    }
                    path.push(e.local_name().as_ref().to_vec());
                }
                Event::End(e) if e.local_name().as_ref() != b"Component" => {
                    path.pop();
                }
                Event::DocType(_) => return Err("Unsupported BCF doctype".into()),
                Event::Eof => break,
                _ => {}
            }
        }
        Ok(found
            .into_iter()
            .filter_map(|id| self.elements.get(&id))
            .collect())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn quantities_and_bcf_targets_reopen_with_source_ids() {
        let text = "ISO-10303-21;HEADER;ENDSEC;DATA;#1=IFCWALL('3GID',$,'Wall; A',$,$,$,$,$,$);#2=IFCQUANTITYLENGTH('Length',$,$,2.5,$);#3=IFCELEMENTQUANTITY('Q',$,$,$,$,(#2));#4=IFCRELDEFINESBYPROPERTIES('R',$,$,$,(#1),#3);#5=IFCFURNITURE($);ENDSEC;END-ISO-10303-21;";
        let a = Exchange::read(text).unwrap();
        let b = Exchange::read(a.write_ifc()).unwrap();
        assert_eq!(b.quantities[&b.relationships[&1][0]].value, 2.5);
        assert_eq!(b.unsupported, [(5, "IFCFURNITURE".into())]);
        assert_eq!(b.selected("<VisualizationInfo><Components><Selection><Component IfcGuid='3GID'/></Selection></Components></VisualizationInfo>").unwrap()[0].step,1);
    }
}

/// One BCF topic and the IFC elements selected by its referenced viewpoints.
#[derive(Debug)]
pub struct Issue {
    pub topic: String,
    pub elements: BTreeSet<u32>,
}
/// Read BCF 2.x markup and its sibling visualization files without extracting the archive.
pub fn issues(ifc: &Exchange, archive: &[u8]) -> Result<Vec<Issue>, String> {
    use std::io::{Cursor, Read};
    if archive.len() > BYTES {
        return Err("BCF archive byte limit".into());
    }
    let mut zip = zip::ZipArchive::new(Cursor::new(archive)).map_err(|e| e.to_string())?;
    if zip.len() > 512 {
        return Err("BCF archive entry limit".into());
    }
    let mut files = BTreeMap::new();
    let mut total = 0usize;
    for i in 0..zip.len() {
        let entry = zip.by_index(i).map_err(|e| e.to_string())?;
        let path = entry.name().to_owned();
        if !path.ends_with("/markup.bcf") && !path.ends_with(".bcfv") {
            continue;
        }
        if path
            .split('/')
            .any(|p| p.is_empty() || p == "." || p == "..")
            || path.contains('\\')
        {
            return Err("Invalid BCF path".into());
        }
        let limit = BYTES - total;
        if entry.size() > limit as u64 {
            return Err("BCF expanded byte limit".into());
        }
        let mut contents = String::new();
        entry
            .take(limit as u64 + 1)
            .read_to_string(&mut contents)
            .map_err(|e| e.to_string())?;
        if contents.len() > limit {
            return Err("BCF expanded byte limit".into());
        }
        total += contents.len();
        if files.insert(path, contents).is_some() {
            return Err("Duplicate BCF member".into());
        }
    }
    let mut issues = Vec::new();
    let mut referenced_bytes = 0usize;
    for (path, markup) in files.iter().filter(|(p, _)| p.ends_with("/markup.bcf")) {
        let folder = path.strip_suffix("markup.bcf").unwrap();
        let mut reader = Reader::from_str(markup);
        let mut topic = None;
        let mut in_view = false;
        let mut ids = BTreeSet::new();
        loop {
            match reader.read_event().map_err(|e| e.to_string())? {
                Event::Start(e) | Event::Empty(e) if e.local_name().as_ref() == b"Topic" => {
                    let a = e
                        .try_get_attribute("Guid")
                        .map_err(|e| e.to_string())?
                        .ok_or("BCF topic without Guid")?;
                    topic = Some(
                        std::str::from_utf8(&a.value)
                            .map_err(|_| "Invalid topic")?
                            .to_owned(),
                    );
                }
                Event::Start(e) if e.local_name().as_ref() == b"Viewpoint" => in_view = true,
                Event::End(e) if e.local_name().as_ref() == b"Viewpoint" => in_view = false,
                Event::Text(t) if in_view => {
                    let name = std::str::from_utf8(t.as_ref())
                        .map_err(|_| "Invalid viewpoint name")?
                        .trim();
                    if name.is_empty() || name.contains(['/', '\\']) {
                        return Err("Invalid BCF viewpoint name".into());
                    }
                    let view = files
                        .get(&format!("{folder}{name}"))
                        .ok_or("Missing BCF viewpoint")?;
                    referenced_bytes = referenced_bytes
                        .checked_add(view.len())
                        .ok_or("BCF reference limit")?;
                    if referenced_bytes > BYTES {
                        return Err("BCF reference limit".into());
                    }
                    ids.extend(ifc.selected(view)?.into_iter().map(|e| e.step));
                }
                Event::DocType(_) => return Err("Unsupported BCF doctype".into()),
                Event::Eof => break,
                _ => {}
            }
        }
        issues.push(Issue {
            topic: topic.ok_or("Missing BCF topic")?,
            elements: ids,
        });
    }
    Ok(issues)
}
