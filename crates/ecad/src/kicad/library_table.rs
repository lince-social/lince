//! `sym-lib-table` and `fp-lib-table`: the project's library nicknames.
//!
//! Entries are typed; the URI is resolved against the project directory and a URI
//! that is absolute, uses a drive prefix, or escapes the project is refused rather
//! than followed. A project library therefore cannot reach outside the package.
use crate::Result;
use crate::kicad::LIB_TABLE_VERSION;
use crate::kicad::sexpr::{Atom, Node, Rewrite, Source};
use std::path::{Component, Path, PathBuf};

/// Maximum number of nicknames in one table.
pub const MAX_ENTRIES: usize = 1024;

/// Which of the two tables this is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TableKind {
    /// `sym-lib-table`, symbols for the schematic editor.
    Symbol,
    /// `fp-lib-table`, footprints for the board editor.
    Footprint,
}
impl TableKind {
    /// The root head symbol of this table.
    pub fn head(self) -> &'static str {
        match self {
            Self::Symbol => "sym_lib_table",
            Self::Footprint => "fp_lib_table",
        }
    }
    /// The conventional file name of this table.
    pub fn file(self) -> &'static str {
        match self {
            Self::Symbol => "sym-lib-table",
            Self::Footprint => "fp-lib-table",
        }
    }
    /// The project-relative library a `lince`-authored project registers.
    pub fn ailuros_uri(self) -> &'static str {
        match self {
            Self::Symbol => "${KIPRJMOD}/Ailuros.kicad_sym",
            Self::Footprint => "${KIPRJMOD}/Ailuros.pretty",
        }
    }
    fn of(head: &str) -> Option<Self> {
        match head {
            "sym_lib_table" => Some(Self::Symbol),
            "fp_lib_table" => Some(Self::Footprint),
            _ => None,
        }
    }
}

/// One nickname.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LibraryEntry {
    /// Nickname used by `lib_id` references, for example `Ailuros`.
    pub name: String,
    /// Plugin type, for example `KiCad`.
    pub kind: String,
    /// Library URI, usually `${KIPRJMOD}`-relative.
    pub uri: String,
    /// Plugin options, often empty.
    pub options: String,
    /// Free description, often empty.
    pub descr: String,
    /// Pre-order index of the `(lib ...)` node this came from, or `None` when the
    /// entry was built in memory.
    pub node: Option<usize>,
}
impl LibraryEntry {
    /// A project-local entry for the `Ailuros` nickname.
    pub fn ailuros(kind: TableKind) -> Self {
        Self {
            name: "Ailuros".into(),
            kind: "KiCad".into(),
            uri: kind.ailuros_uri().into(),
            options: String::new(),
            descr: String::new(),
            node: None,
        }
    }
    /// The `(lib ...)` node for this entry.
    pub fn node(&self) -> Node {
        let field =
            |head: &str, value: &str| Node::list(head, vec![Node::Atom(Atom::string(value))]);
        Node::list(
            "lib",
            vec![
                field("name", &self.name),
                field("type", &self.kind),
                field("uri", &self.uri),
                field("options", &self.options),
                field("descr", &self.descr),
            ],
        )
    }
}

/// A parsed library table.
#[derive(Clone, Debug)]
pub struct LibraryTable {
    source: Source,
    kind: TableKind,
    version: u32,
    writable: bool,
    entries: Vec<LibraryEntry>,
}

impl LibraryTable {
    /// Parse a library table.
    pub fn parse(file: &str, bytes: &[u8]) -> Result<Self> {
        let source = Source::parse(file, bytes)?;
        let kind = TableKind::of(source.kind()).ok_or_else(|| {
            format!(
                "{file}: root construct {:?} is neither sym_lib_table nor fp_lib_table",
                source.kind()
            )
        })?;
        let version_node = source
            .child_named(0, "version")
            .ok_or_else(|| format!("{file}: library table has no (version ...)"))?;
        let version = source
            .node(version_node)
            .and_then(|n| n.text(1))
            .and_then(|t| t.parse::<u32>().ok())
            .ok_or_else(|| {
                format!(
                    "{}: (version ...) is not an integer",
                    source.where_is(version_node)
                )
            })?;
        if version > LIB_TABLE_VERSION {
            // Table versions are small integers, not dates: a higher one is newer
            // than this codec, so the file stays readable and read-only.
            return Ok(Self {
                kind,
                version,
                writable: false,
                entries: Vec::new(),
                source,
            });
        }
        let lib_nodes = source.children_named(0, "lib");
        if lib_nodes.len() > MAX_ENTRIES {
            return Err(format!(
                "{file}: {} nicknames exceeds the {MAX_ENTRIES} entry limit",
                lib_nodes.len()
            ));
        }
        let mut entries = Vec::new();
        for index in lib_nodes {
            let node = source
                .node(index)
                .ok_or_else(|| format!("{file}: lost library entry {index}"))?;
            let field = |head: &str| -> Result<String> {
                node.child(head)
                    .and_then(|n| n.text(1))
                    .map(str::to_string)
                    .ok_or_else(|| {
                        format!(
                            "{}: library entry has no ({head} ...)",
                            source.where_is(index)
                        )
                    })
            };
            let entry = LibraryEntry {
                name: field("name")?,
                kind: field("type")?,
                uri: field("uri")?,
                options: node
                    .child("options")
                    .and_then(|n| n.text(1))
                    .unwrap_or_default()
                    .to_string(),
                descr: node
                    .child("descr")
                    .and_then(|n| n.text(1))
                    .unwrap_or_default()
                    .to_string(),
                node: Some(index),
            };
            if entry.name.trim().is_empty() {
                return Err(format!(
                    "{}: library nickname is empty",
                    source.where_is(index)
                ));
            }
            if entries.iter().any(|e: &LibraryEntry| e.name == entry.name) {
                return Err(format!(
                    "{}: duplicate library nickname {:?}",
                    source.where_is(index),
                    entry.name
                ));
            }
            entries.push(entry);
        }
        Ok(Self {
            kind,
            version,
            writable: true,
            entries,
            source,
        })
    }

    /// A project-local table registering only the `Ailuros` nickname, written in
    /// the formatting the reference project uses.
    pub fn blank(kind: TableKind) -> Self {
        let entry = LibraryEntry::ailuros(kind);
        let text = format!(
            "({} (version {LIB_TABLE_VERSION})\n  {})\n",
            kind.head(),
            crate::kicad::sexpr::write(&entry.node())
        );
        let source = Source::parse(kind.file(), text.as_bytes())
            .unwrap_or_else(|why| unreachable!("authored library table must parse: {why}"));
        Self {
            kind,
            version: LIB_TABLE_VERSION,
            writable: true,
            entries: vec![LibraryEntry {
                node: source.child_named(0, "lib"),
                ..entry
            }],
            source,
        }
    }

    /// Which table this is.
    pub fn kind(&self) -> TableKind {
        self.kind
    }
    /// Table format version.
    pub fn version(&self) -> u32 {
        self.version
    }
    /// False when the table is newer than this codec and must stay read-only.
    pub fn writable(&self) -> bool {
        self.writable
    }
    /// The parsed source, for span-level questions.
    pub fn source(&self) -> &Source {
        &self.source
    }
    /// The bytes to save. Unchanged after parsing.
    pub fn bytes(&self) -> &[u8] {
        self.source.bytes()
    }
    /// Every nickname.
    pub fn entries(&self) -> &[LibraryEntry] {
        &self.entries
    }
    /// One nickname.
    pub fn entry(&self, nickname: &str) -> Option<&LibraryEntry> {
        self.entries.iter().find(|e| e.name == nickname)
    }

    /// Resolve an entry's URI to a path inside `project_dir`. Refuses an absolute
    /// URI, a remote scheme, a drive prefix, a backslash, and any path that leaves
    /// the project directory.
    pub fn resolve(&self, entry: &LibraryEntry, project_dir: &Path) -> Result<PathBuf> {
        let at = entry
            .node
            .map(|n| self.source.where_is(n))
            .unwrap_or_else(|| self.source.file().to_string());
        let uri = entry.uri.trim();
        if uri.is_empty() {
            return Err(format!("{at}: library {:?} has an empty uri", entry.name));
        }
        if uri.contains('\\') {
            return Err(format!(
                "{at}: library {:?} uri {uri:?} uses a backslash, which is not a portable separator",
                entry.name
            ));
        }
        if uri.contains("://") {
            return Err(format!(
                "{at}: library {:?} uri {uri:?} names a remote scheme; only project-relative libraries are accepted",
                entry.name
            ));
        }
        let relative = match uri
            .strip_prefix("${KIPRJMOD}")
            .or_else(|| uri.strip_prefix("$(KIPRJMOD)"))
        {
            Some(rest) => rest.trim_start_matches('/'),
            None => {
                if uri.starts_with('/') || uri.starts_with('$') || uri.contains(':') {
                    return Err(format!(
                        "{at}: library {:?} uri {uri:?} is absolute or environment-relative; use ${{KIPRJMOD}}",
                        entry.name
                    ));
                }
                uri
            }
        };
        if relative.is_empty() {
            return Err(format!(
                "{at}: library {:?} uri {uri:?} resolves to the project directory itself",
                entry.name
            ));
        }
        let mut out = PathBuf::from(project_dir);
        for component in Path::new(relative).components() {
            match component {
                Component::Normal(part) => out.push(part),
                Component::CurDir => {}
                Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                    return Err(format!(
                        "{at}: library {:?} uri {uri:?} escapes the project directory",
                        entry.name
                    ));
                }
            }
        }
        Ok(out)
    }

    /// Register a nickname, appending it when it is absent and refusing a second,
    /// different definition of the same nickname.
    pub fn register(&mut self, entry: &LibraryEntry) -> Result<()> {
        if !self.writable {
            return Err(format!(
                "{}: table version {} is newer than this codec; it stays read-only",
                self.source.file(),
                self.version
            ));
        }
        if let Some(existing) = self.entry(&entry.name) {
            if existing.uri == entry.uri && existing.kind == entry.kind {
                return Ok(());
            }
            return Err(format!(
                "{}: nickname {:?} already resolves to {:?}; refusing to redirect it to {:?}",
                self.source.file(),
                entry.name,
                existing.uri,
                entry.uri
            ));
        }
        if self.entries.len() >= MAX_ENTRIES {
            return Err(format!(
                "{}: nickname limit {MAX_ENTRIES} reached",
                self.source.file()
            ));
        }
        self.source.rewrite(&[Rewrite::Append {
            parent: 0,
            node: entry.node(),
        }])?;
        let file = self.source.file().to_string();
        let bytes = self.source.bytes().to_vec();
        *self = Self::parse(&file, &bytes)?;
        Ok(())
    }

    /// Register the `Ailuros` project library in this table.
    pub fn register_ailuros(&mut self) -> Result<()> {
        let entry = LibraryEntry::ailuros(self.kind);
        self.register(&entry)
    }

    /// Whether this codec can write the table, which it cannot once the file
    /// declares a version it does not know.
    pub fn supported(&self) -> bool {
        self.version <= LIB_TABLE_VERSION
    }
}
