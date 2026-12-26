pub(super) mod safety;
mod template;
use super::*;
use lingua::ProjectedRecord;
pub use template::{Input, Template};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Project {
    pub root: String,
    pub parts: BTreeMap<String, String>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Reference {
    uid: String,
    file: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Part<'a> {
    version: u32,
    workspace: String,
    items: std::borrow::Cow<'a, [Item]>,
}

fn part_name(owner: &str, id: &str) -> Result<String, String> {
    if !crate::valid_uid(owner, "r") || !crate::valid_uid(id, "r") || owner == id {
        return Err("Invalid workspace part identity.".into());
    }
    Ok(format!("Part-{}-{}.lingua", &owner[2..], &id[2..]))
}

fn render(header: ProjectedRecord, namespace: &str, mut fields: Value) -> Result<String, String> {
    let slug = header
        .slug
        .as_ref()
        .ok_or("A workspace header needs a slug.")?;
    map_keys(&mut fields, true)?;
    let mut source = lingua::render_record(&header).map_err(error)?;
    source.push('\n');
    source.push_str(&lingua::extension::render(slug, namespace, &fields).map_err(error)?);
    if source.len() > MAX_SOURCE {
        return Err("Workspace document exceeds 4 MiB.".into());
    }
    Ok(source)
}

impl Project {
    const MAX_PARTS: usize = 128;
    pub const MAX_BYTES: usize = 32 << 20;

    pub fn read(
        root: String,
        load: impl FnMut(&str) -> Result<String, String>,
    ) -> Result<(Self, Definition), String> {
        Self::decode(root, load, None)
    }

    fn decode(
        root: String,
        mut load: impl FnMut(&str) -> Result<String, String>,
        mut slots: Option<&mut template::Slots>,
    ) -> Result<(Self, Definition), String> {
        let (header, mut fields) = parse_document(&root, NAMESPACE)?;
        if let Some(inputs) = &mut slots {
            inputs.declarations(&mut fields)?;
            inputs.extract(&mut fields)?;
        }
        let refs: Vec<Reference> = fields
            .as_object_mut()
            .and_then(|m| m.remove("fragments"))
            .map(serde_json::from_value)
            .transpose()
            .map_err(error)?
            .unwrap_or_default();
        let mut layout: Layout = serde_json::from_value(fields).map_err(error)?;
        if refs.len() > Self::MAX_PARTS || !refs.is_empty() && !layout.items.is_empty() {
            return Err("List at most 128 parts and keep split items in those parts.".into());
        }
        let mut bytes = root.len();
        let mut parts = BTreeMap::new();
        for reference in refs {
            let name = part_name(&header.uid, &reference.uid)?;
            if name != reference.file || parts.contains_key(&name) {
                return Err("Use unique workspace-local part names.".into());
            }
            let source = load(&name)?;
            bytes = bytes.saturating_add(source.len());
            if bytes > Self::MAX_BYTES {
                return Err("Workspace project exceeds 32 MiB.".into());
            }
            let (record, mut fields) = parse_document(&source, PART_NAMESPACE)?;
            if let Some(inputs) = &mut slots {
                inputs.extract(&mut fields)?;
            }
            let part: Part<'_> = serde_json::from_value(fields).map_err(error)?;
            if record.uid != reference.uid
                || part.version != 1
                || part.workspace != header.uid
                || layout.items.len() + part.items.len() > crate::canvas::MAX_STATE_PLACEMENTS
            {
                return Err("Mismatched or oversized workspace part.".into());
            }
            layout.items.extend(part.items.into_owned());
            parts.insert(name, source);
        }
        let definition = Definition {
            uid: header.uid,
            slug: header.slug.ok_or("Missing workspace slug.")?,
            name: header.head,
            description: header.body,
            layout,
        };
        definition.validate()?;
        Ok((Self { root, parts }, definition))
    }

    pub fn definition(&self) -> Result<Definition, String> {
        let (loaded, definition) = Self::read(self.root.clone(), |name| {
            self.parts
                .get(name)
                .cloned()
                .ok_or_else(|| "Missing workspace part.".into())
        })?;
        if loaded.parts.len() != self.parts.len() {
            return Err("Unexpected workspace part.".into());
        }
        Ok(definition)
    }

    pub(super) fn single(definition: &Definition) -> Result<Self, String> {
        Self::encode(definition, false, None)
    }

    pub fn render(definition: &Definition, split: bool) -> Result<Self, String> {
        Self::encode(definition, split || Self::requires_split(definition)?, None)
    }

    pub fn requires_split(definition: &Definition) -> Result<bool, String> {
        Ok(definition.layout.items.len() > 4096
            || crate::json::encoded_len(&definition.layout).map_err(error)? > 768 * 1024)
    }

    fn encode(
        definition: &Definition,
        split: bool,
        slots: Option<&template::Slots>,
    ) -> Result<Self, String> {
        definition.validate()?;
        let header = ProjectedRecord {
            uid: definition.uid.clone(),
            slug: Some(definition.slug.clone()),
            head: definition.name.clone(),
            body: definition.description.clone(),
            quantity: Some(("0".into(), None)),
            assertions: vec![],
        };
        let mut parts = BTreeMap::new();
        let mut fields = serde_json::to_value(&definition.layout).map_err(error)?;
        if split && !definition.layout.items.is_empty() {
            fields["items"] = Value::Array(Vec::new());
            let mut refs = Vec::new();
            let mut remaining = &definition.layout.items[..];
            let count = remaining.len().div_ceil(2).clamp(1, 128);
            while !remaining.is_empty() {
                let mut n = count.min(remaining.len());
                while n > 1
                    && crate::json::encoded_len(&remaining[..n]).map_err(error)? > 768 * 1024
                {
                    n = n.div_ceil(2);
                }
                let (items, rest) = remaining.split_at(n);
                remaining = rest;
                let ordinal = refs.len() + 1;
                if ordinal > Self::MAX_PARTS {
                    return Err("Too many workspace parts.".into());
                }
                let digest =
                    crate::json::sha256(&("workspace.part.v1", &definition.uid, ordinal, items))
                        .map_err(error)?;
                let bits = u128::from_be_bytes(
                    digest[..16]
                        .try_into()
                        .map_err(|_| "Invalid part digest.")?,
                );
                let uid = format!("r_{}", crate::ulid_from((bits >> 80) as u64, bits));
                let file = part_name(&definition.uid, &uid)?;
                let header = ProjectedRecord {
                    uid: uid.clone(),
                    slug: Some(format!("part-{ordinal}")),
                    head: format!("Workspace part {ordinal}"),
                    body: String::new(),
                    quantity: Some(("0".into(), None)),
                    assertions: vec![],
                };
                let mut fields = serde_json::to_value(Part {
                    version: 1,
                    workspace: definition.uid.clone(),
                    items: std::borrow::Cow::Borrowed(items),
                })
                .map_err(error)?;
                if let Some(slots) = slots {
                    slots.insert(&mut fields, false)?;
                }
                parts.insert(file.clone(), render(header, PART_NAMESPACE, fields)?);
                refs.push(Reference { uid, file });
            }
            fields["fragments"] = serde_json::to_value(refs).map_err(error)?;
        }
        if let Some(slots) = slots {
            slots.insert(&mut fields, true)?;
        }
        let project = Self {
            root: render(header, NAMESPACE, fields)?,
            parts,
        };
        if slots.is_none() && project.definition()? != *definition {
            return Err("The workspace did not round-trip through Lingua.".into());
        }
        Ok(project)
    }
}
