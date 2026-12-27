pub(super) mod safety;
mod template;
use super::*;
use lingua::ProjectedRecord;
use std::sync::Arc;
pub use template::{Input, Template};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Project {
    pub root: String,
    pub parts: BTreeMap<String, String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Baseline {
    name: String,
    project: Project,
}

#[derive(Clone)]
struct VerifiedPart {
    source: Arc<str>,
    items: Arc<[Item]>,
    generated: Option<[u8; 32]>,
}

#[derive(Default)]
pub struct PartCache {
    sources: BTreeMap<String, VerifiedPart>,
    reused: usize,
}

impl PartCache {
    pub fn render(&mut self, definition: &Definition, split: bool) -> Result<Project, String> {
        Project::encode_with(
            definition,
            split || Project::requires_split(definition)?,
            None,
            Some(self),
        )
    }

    pub fn read(
        &mut self,
        root: String,
        load: impl FnMut(&str) -> Result<String, String>,
    ) -> Result<(Project, Definition), String> {
        Project::decode_parts(root, load, None, Some(self))
    }

    pub fn definition(&mut self, project: &Project) -> Result<Definition, String> {
        project.verify(Some(self))
    }

    pub fn reused(&self) -> usize {
        self.reused
    }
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

pub(super) fn item_metadata(fields: &mut Value, encode: bool) -> Result<(), String> {
    let Some(items) = fields.get_mut("items").and_then(Value::as_array_mut) else {
        return Ok(());
    };
    let defaults = serde_json::to_value(Metadata::default()).map_err(error)?;
    let defaults = defaults
        .as_object()
        .ok_or("Missing workspace metadata schema.")?;
    for item in items {
        let Some(metadata) = item.get_mut("metadata").and_then(Value::as_object_mut) else {
            continue;
        };
        if encode {
            metadata.retain(|key, value| defaults.get(key) != Some(value));
        } else {
            for (key, value) in defaults {
                if !metadata.contains_key(key) {
                    metadata.insert(key.clone(), value.clone());
                }
            }
        }
    }
    Ok(())
}

fn render(header: ProjectedRecord, namespace: &str, mut fields: Value) -> Result<String, String> {
    let slug = header
        .slug
        .as_ref()
        .ok_or("A workspace header needs a slug.")?;
    item_metadata(&mut fields, true)?;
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
    const SPLIT_BYTES: usize = 192 * 1024;
    pub const MAX_BYTES: usize = 32 << 20;

    pub fn renamed(name: &str) -> bool {
        name.len() <= 190
            && !name.starts_with(['.', ' '])
            && !name.starts_with("Part-")
            && !name.starts_with("Workspace-")
            && name.strip_suffix(".lingua").is_some_and(|stem| {
                !stem.is_empty()
                    && stem
                        .chars()
                        .all(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_' | '.'))
            })
    }

    pub fn archive(&self, filename: &str) -> Result<String, String> {
        if Self::renamed(filename) {
            #[derive(Serialize)]
            struct Named<'a> {
                name: &'a str,
                project: &'a Project,
            }
            serde_json::to_string(&Named {
                name: filename,
                project: self,
            })
            .map_err(error)
        } else if self.parts.is_empty() {
            Ok(self.root.clone())
        } else {
            serde_json::to_string(self).map_err(error)
        }
    }

    pub fn baseline(source: &str) -> Result<(Option<String>, Self), String> {
        if source.starts_with("{\"name\":") {
            let saved: Baseline = serde_json::from_str(source).map_err(error)?;
            if !Self::renamed(&saved.name) {
                return Err("Invalid workspace checkpoint filename.".into());
            }
            Ok((Some(saved.name), saved.project))
        } else if source.starts_with("{\"root\":") {
            Ok((None, serde_json::from_str(source).map_err(error)?))
        } else {
            Ok((
                None,
                Self {
                    root: source.into(),
                    parts: BTreeMap::new(),
                },
            ))
        }
    }

    pub fn root_uid(source: &str) -> Result<String, String> {
        let (header, _) = parse_document(source, NAMESPACE)?;
        if !crate::valid_uid(&header.uid, "r") {
            return Err("Missing workspace identity.".into());
        }
        Ok(header.uid)
    }

    pub fn read(
        root: String,
        load: impl FnMut(&str) -> Result<String, String>,
    ) -> Result<(Self, Definition), String> {
        Self::decode(root, load, None)
    }

    fn decode(
        root: String,
        load: impl FnMut(&str) -> Result<String, String>,
        slots: Option<&mut template::Slots>,
    ) -> Result<(Self, Definition), String> {
        Self::decode_parts(root, load, slots, None)
    }

    fn decode_parts(
        root: String,
        mut load: impl FnMut(&str) -> Result<String, String>,
        mut slots: Option<&mut template::Slots>,
        cache: Option<&mut PartCache>,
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
        let mut checked = BTreeMap::new();
        let mut reused = 0;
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
            if let Some(part) = cache.as_ref().and_then(|c| c.sources.get(&name))
                && part.source.as_ref() == source
            {
                if layout.items.len() + part.items.len() > crate::canvas::MAX_STATE_PLACEMENTS {
                    return Err("Oversized workspace part.".into());
                }
                layout.items.extend_from_slice(&part.items);
                checked.insert(name.clone(), part.clone());
                parts.insert(name, source);
                reused += 1;
                continue;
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
            if cache.is_some() {
                checked.insert(
                    name.clone(),
                    VerifiedPart {
                        source: Arc::from(source.as_str()),
                        items: Arc::from(part.items.as_ref()),
                        generated: None,
                    },
                );
            }
            layout.items.extend(part.items.into_owned());
            parts.insert(name, source);
        }
        let definition = Definition {
            uid: header.uid,
            slug: header.slug.ok_or("Missing workspace slug.")?,
            name: header.head,
            description: header
                .body
                .strip_suffix('\n')
                .unwrap_or(&header.body)
                .to_owned(),
            layout,
        };
        definition.validate()?;
        if let Some(cache) = cache {
            cache.sources = checked;
            cache.reused = reused;
        }
        Ok((Self { root, parts }, definition))
    }

    pub fn preserve_layout(&mut self, previous: &Self) -> Result<bool, String> {
        fn update(original: &str, rendered: &mut String) -> Result<bool, String> {
            if original == rendered {
                return Ok(false);
            }
            let Some(text) = lingua::extension::preserve_layout(original, rendered) else {
                return Err("Cannot preserve the previous workspace layout.".into());
            };
            if text.len() > MAX_SOURCE {
                return Err("Workspace source exceeds 4 MiB.".into());
            }
            let changed = *rendered != text;
            *rendered = text;
            Ok(changed)
        }
        fn names(project: &Project) -> Result<Vec<Reference>, String> {
            if project.parts.is_empty() {
                return Ok(Vec::new());
            }
            let (_, mut root) = parse_document(&project.root, NAMESPACE)?;
            serde_json::from_value(root["fragments"].take()).map_err(error)
        }
        let mut changed = false;
        for (old, new) in names(previous)?.into_iter().zip(names(self)?) {
            if let (Some(before), Some(after)) =
                (previous.parts.get(&old.file), self.parts.get_mut(&new.file))
            {
                changed |= update(before, after)?;
            }
        }
        changed |= update(&previous.root, &mut self.root)?;
        if self.root.len() + self.parts.values().map(String::len).sum::<usize>() > Self::MAX_BYTES {
            return Err("Workspace project exceeds 32 MiB.".into());
        }
        Ok(changed)
    }

    pub fn definition(&self) -> Result<Definition, String> {
        self.verify(None)
    }

    fn verify(&self, cache: Option<&mut PartCache>) -> Result<Definition, String> {
        let (loaded, definition) = Self::decode_parts(
            self.root.clone(),
            |name| {
                self.parts
                    .get(name)
                    .cloned()
                    .ok_or_else(|| "Missing workspace part.".into())
            },
            None,
            cache,
        )?;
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
        Ok(definition.layout.items.len() > 1024
            || crate::json::encoded_len(&definition.layout).map_err(error)? > Self::SPLIT_BYTES)
    }

    fn encode(
        definition: &Definition,
        split: bool,
        slots: Option<&template::Slots>,
    ) -> Result<Self, String> {
        Self::encode_with(definition, split, slots, None)
    }

    fn encode_with(
        definition: &Definition,
        split: bool,
        slots: Option<&template::Slots>,
        mut cache: Option<&mut PartCache>,
    ) -> Result<Self, String> {
        definition.validate()?;
        let mut generated = Vec::new();
        let header = ProjectedRecord {
            uid: definition.uid.clone(),
            slug: Some(definition.slug.clone()),
            head: definition.name.clone(),
            body: definition.description.clone(),
            quantity: Some(("0".into(), None)),
            assertions: vec![],
        };
        let mut parts = BTreeMap::new();
        let layout = &definition.layout;
        let root;
        let mut fields = if split {
            root = Layout {
                environment: layout.environment.clone(),
                version: layout.version,
                physics: layout.physics,
                rules: layout.rules,
                themes: layout.themes.clone(),
                theme: layout.theme.clone(),
                tokens: layout.tokens.clone(),
                tiling: layout.tiling.clone(),
                items: Vec::new(),
            };
            serde_json::to_value(&root)
        } else {
            serde_json::to_value(layout)
        }
        .map_err(error)?;
        if split && !definition.layout.items.is_empty() {
            let mut refs = Vec::new();
            let mut remaining = &definition.layout.items[..];
            let count = remaining.len().div_ceil(2).clamp(1, 128);
            while !remaining.is_empty() {
                let mut n = count.min(remaining.len());
                while n > 1
                    && crate::json::encoded_len(&remaining[..n]).map_err(error)? > Self::SPLIT_BYTES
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
                if let Some(cache) = cache.as_ref() {
                    generated.push((digest, file.clone()));
                    if let Some(part) = cache.sources.get(&file)
                        && part.generated == Some(digest)
                        && part.items.as_ref() == items
                    {
                        parts.insert(file.clone(), part.source.to_string());
                        refs.push(Reference { uid, file });
                        continue;
                    }
                }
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
        if slots.is_none() && project.verify(cache.as_deref_mut())? != *definition {
            return Err("The workspace did not round-trip through Lingua.".into());
        }
        if let Some(cache) = cache {
            for (digest, file) in generated {
                cache
                    .sources
                    .get_mut(&file)
                    .ok_or("Missing verified part.")?
                    .generated = Some(digest);
            }
        }
        Ok(project)
    }
}
