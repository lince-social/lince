//! Bounded, lossless s-expression reader and writer for KiCad sources.
//!
//! Lossless means three things at once. Numbers keep their original text, so `0`
//! never becomes `0.0`. Quoting is recorded per atom, so a bare symbol stays bare
//! and a quoted string stays quoted. And every node keeps the byte span it came
//! from, so a [`Source`] can answer an unchanged save with the original bytes and
//! answer a changed save by rewriting only the affected spans in place. That is
//! how a no-op save compares byte for byte at the source level.
use crate::Result;

/// Maximum nesting depth accepted by the reader.
pub const MAX_DEPTH: usize = 64;
/// Maximum number of nodes (atoms plus lists) accepted by the reader.
pub const MAX_NODES: usize = 1_000_000;
/// Maximum length in bytes of a single atom.
pub const MAX_ATOM: usize = 65_536;
/// Maximum input size in bytes.
pub const MAX_BYTES: usize = 64 * 1024 * 1024;

/// One atom. The variant records how the atom was spelled in the source, which is
/// what makes the writer reproduce the original bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Atom {
    /// A bare token that is not a number, for example `thru_hole`.
    Symbol(String),
    /// A double-quoted string. The payload is decoded; the writer re-escapes it.
    String(String),
    /// A bare token that reads as a number, kept as its original text.
    Number(String),
}
impl Atom {
    /// The decoded text of any atom.
    pub fn text(&self) -> &str {
        match self {
            Self::Symbol(t) | Self::String(t) | Self::Number(t) => t,
        }
    }
    /// True when the atom was quoted in the source.
    pub fn quoted(&self) -> bool {
        matches!(self, Self::String(_))
    }
    /// Numeric value for consumers that need one. Works for a `Number` and for a
    /// quoted string that happens to hold a number.
    pub fn as_f64(&self) -> Option<f64> {
        self.text().parse::<f64>().ok()
    }
    /// A quoted string atom.
    pub fn string(text: impl Into<String>) -> Self {
        Self::String(text.into())
    }
    /// A bare symbol atom.
    pub fn symbol(text: impl Into<String>) -> Self {
        Self::Symbol(text.into())
    }
    /// A bare numeric atom holding exactly `text`.
    pub fn number(text: impl Into<String>) -> Self {
        Self::Number(text.into())
    }
}

/// One node of the tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Node {
    /// A leaf.
    Atom(Atom),
    /// A parenthesised list.
    List(Vec<Node>),
}
impl Node {
    /// The head symbol of a list, if it starts with a bare token.
    pub fn head(&self) -> Option<&str> {
        match self {
            Self::List(items) => match items.first() {
                Some(Self::Atom(a)) if !a.quoted() => Some(a.text()),
                _ => None,
            },
            Self::Atom(_) => None,
        }
    }
    /// The items of a list, or an empty slice for an atom.
    pub fn items(&self) -> &[Node] {
        match self {
            Self::List(items) => items,
            Self::Atom(_) => &[],
        }
    }
    /// The atom at `index` inside a list.
    pub fn atom(&self, index: usize) -> Option<&Atom> {
        match self.items().get(index) {
            Some(Self::Atom(a)) => Some(a),
            _ => None,
        }
    }
    /// The decoded text of the atom at `index`.
    pub fn text(&self, index: usize) -> Option<&str> {
        self.atom(index).map(Atom::text)
    }
    /// The first direct child list whose head is `head`.
    pub fn child(&self, head: &str) -> Option<&Node> {
        self.items().iter().find(|n| n.head() == Some(head))
    }
    /// Every direct child list whose head is `head`.
    pub fn children<'a>(&'a self, head: &'a str) -> impl Iterator<Item = &'a Node> {
        self.items().iter().filter(move |n| n.head() == Some(head))
    }
    /// Total node count of this subtree, counting this node.
    pub fn size(&self) -> usize {
        1 + self.items().iter().map(Node::size).sum::<usize>()
    }
    /// Build a list from a head symbol and further items.
    pub fn list(head: &str, rest: Vec<Node>) -> Node {
        let mut items = vec![Node::Atom(Atom::symbol(head))];
        items.extend(rest);
        Node::List(items)
    }
}

/// Half-open byte range of a node inside the original source.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span {
    /// First byte.
    pub start: usize,
    /// One past the last byte.
    pub end: usize,
}

/// One in-place rewrite of a parsed source.
#[derive(Clone, Debug)]
pub enum Rewrite {
    /// Replace a node's bytes with a serialized replacement.
    Replace {
        /// Pre-order index of the node to replace.
        node: usize,
        /// Replacement subtree.
        with: Node,
    },
    /// Delete a node, and its whole line when the node owns that line.
    Delete {
        /// Pre-order index of the node to delete.
        node: usize,
    },
    /// Insert a new last child of a list.
    Append {
        /// Pre-order index of the parent list.
        parent: usize,
        /// Subtree to insert.
        node: Node,
    },
}

/// All byte offsets and indices fit in 32 bits under the reader's limits.
/// Indexing by parent and ordinal keeps lookups bounded by the nesting
/// depth and lets a search jump over any unrelated subtree.
#[derive(Clone, Copy, Debug)]
struct Location {
    start: u32,
    end: u32,
    parent: u32,
    ordinal: u32,
    after: u32,
}

const _: () = assert!(MAX_BYTES <= u32::MAX as usize && MAX_NODES <= u32::MAX as usize);

/// A parsed KiCad source: the original bytes, the tree, and one span per node in
/// pre-order. Node indices are pre-order positions and stay valid until a
/// [`Source::rewrite`] call, which re-parses and renumbers.
#[derive(Clone, Debug)]
pub struct Source {
    file: String,
    bytes: Vec<u8>,
    root: Node,
    spans: Vec<Location>,
    // Repeated line lookups during board and footprint reading must not
    // rescan every earlier construct. Rebuilt with the tree on a rewrite.
    newlines: std::sync::OnceLock<Box<[u32]>>,
}

impl Source {
    /// Parse `bytes` as the contents of `file`. The file name appears in every
    /// error so a finding can be traced back to its source.
    pub fn parse(file: &str, bytes: &[u8]) -> Result<Self> {
        if bytes.len() > MAX_BYTES {
            return Err(format!(
                "{file}: {} bytes exceeds the {MAX_BYTES} byte s-expression limit",
                bytes.len()
            ));
        }
        std::str::from_utf8(bytes)
            .map_err(|e| format!("{file}: not UTF-8 ({e})"))?;
        let mut reader = Reader {
            file,
            bytes,
            pos: 0,
            nodes: 0,
            spans: Vec::new(),
        };
        reader.skip_space();
        let root = reader.node(1, 0, 0)?;
        reader.skip_space();
        if reader.pos != reader.bytes.len() {
            return Err(reader.fault(reader.pos, "trailing content after the root expression"));
        }
        if root.head().is_none() {
            return Err(format!(
                "{file}: the root expression is not a list with a head symbol"
            ));
        }
        let spans = reader.spans;
        Ok(Self {
            file: file.to_string(),
            bytes: bytes.to_vec(),
            root,
            spans,
            newlines: Default::default(),
        })
    }

    /// The file name this source was parsed from.
    pub fn file(&self) -> &str {
        &self.file
    }
    /// The current bytes. Unchanged after parsing, so a no-op save is byte-exact.
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }
    /// The root node.
    pub fn root(&self) -> &Node {
        &self.root
    }
    /// The head symbol of the root, for example `kicad_sch`.
    pub fn kind(&self) -> &str {
        self.root.head().unwrap_or_default()
    }
    /// Total node count.
    pub fn len(&self) -> usize {
        self.spans.len()
    }
    /// Always false: a parsed source holds at least the root node.
    pub fn is_empty(&self) -> bool {
        self.spans.is_empty()
    }
    /// The byte span of a node.
    pub fn span(&self, index: usize) -> Option<Span> {
        let loc = self.spans.get(index)?;
        Some(Span { start: loc.start as usize, end: loc.end as usize })
    }
    /// The node at a pre-order index.
    pub fn node(&self, index: usize) -> Option<&Node> {
        if index == 0 {
            return Some(&self.root);
        }
        let loc = self.spans.get(index)?;
        self.node(loc.parent as usize)?.items().get(loc.ordinal as usize)
    }

    /// 1-based line number of a byte offset.
    pub fn line_of(&self, offset: usize) -> usize {
        // One cumulative count per complete block, independent of the
        // number and length of lines. MAX_BYTES bounds every count.
        const BLOCK: usize = 256;
        let count = |part: &[u8]| part.iter().filter(|b| **b == b'\n').count();
        let end = offset.min(self.bytes.len());
        let blocks = end / BLOCK;
        if blocks == 0 {
            return 1 + count(&self.bytes[..end]);
        }
        let lines = self.newlines.get_or_init(|| {
            self.bytes
                .chunks_exact(BLOCK)
                .scan(0u32, |sum, part| {
                    *sum += count(part) as u32;
                    Some(*sum)
                })
                .collect()
        });
        1 + lines[blocks - 1] as usize + count(&self.bytes[blocks * BLOCK..end])
    }
    /// `file:line` for a node, for error messages that have to be actionable.
    pub fn where_is(&self, index: usize) -> String {
        match self.span(index) {
            Some(span) => format!("{}:{}", self.file, self.line_of(span.start)),
            None => format!("{}:?", self.file),
        }
    }

    /// Pre-order indices of nodes reached by following head symbols from the root.
    /// `find(&["kicad_sch", "symbol"])` lists every top-level symbol instance.
    pub fn find(&self, path: &[&str]) -> Vec<usize> {
        fn descend(source: &Source, i: usize, node: &Node, rest: &[&str], out: &mut Vec<usize>) {
            let Some((&head, tail)) = rest.split_first() else {
                out.push(i);
                return;
            };
            for (index, item) in source.indexed_items(i, node) {
                if item.head() == Some(head) {
                    descend(source, index, item, tail, out);
                }
            }
        }
        let mut out = Vec::new();
        if let Some((&root, tail)) = path.split_first()
            && self.root.head() == Some(root)
        {
            descend(self, 0, &self.root, tail, &mut out);
        }
        out
    }

    fn indexed_items<'a>(&'a self, parent: usize, node: &'a Node) -> impl Iterator<Item = (usize, &'a Node)> {
        node.items().iter().scan(parent + 1, |at, item| {
            let index = *at;
            *at = self.spans[index].after as usize;
            Some((index, item))
        })
    }

    /// Direct child indices of a list node.
    pub fn children(&self, parent: usize) -> Vec<usize> {
        let Some(node) = self.node(parent) else {
            return Vec::new();
        };
        self.indexed_items(parent, node).map(|(i, _)| i).collect()
    }
    /// Direct child indices whose head symbol is `head`.
    pub fn children_named(&self, parent: usize, head: &str) -> Vec<usize> {
        let Some(node) = self.node(parent) else {
            return Vec::new();
        };
        self.indexed_items(parent, node)
            .filter_map(|(i, item)| (item.head() == Some(head)).then_some(i))
            .collect()
    }
    /// First direct child index whose head symbol is `head`.
    pub fn child_named(&self, parent: usize, head: &str) -> Option<usize> {
        self.indexed_items(parent, self.node(parent)?)
            .find_map(|(i, item)| (item.head() == Some(head)).then_some(i))
    }
    /// The UUID carried by a node, if it has a `(uuid ...)` child.
    pub fn uuid(&self, node_index: usize) -> Option<&str> {
        let child = self.child_named(node_index, "uuid")?;
        self.node(child)?.text(1)
    }
    /// Index of the first node under `path` whose `(uuid ...)` is `uuid`.
    pub fn by_uuid(&self, path: &[&str], uuid: &str) -> Option<usize> {
        self.find(path)
            .into_iter()
            .find(|i| self.uuid(*i) == Some(uuid))
    }

    /// Replace one node's bytes with `replacement`, serialized in the indentation
    /// of the line the node started on.
    pub fn splice(&mut self, node_index: usize, replacement: &Node) -> Result<()> {
        self.rewrite(&[Rewrite::Replace {
            node: node_index,
            with: replacement.clone(),
        }])
    }

    /// Apply several rewrites in one pass, then re-parse. Rewrites are resolved
    /// against the current indices, applied from the end of the file backwards so
    /// earlier spans stay valid, and rejected if two of them overlap. On a failed
    /// re-parse the original bytes are restored and the error names the file.
    pub fn rewrite(&mut self, ops: &[Rewrite]) -> Result<()> {
        if ops.is_empty() {
            return Ok(());
        }
        // Resolve first, then apply from the end of the file backwards so earlier
        // spans stay valid. Several inserts at one point land in reverse order of
        // application, so ties break on the ordinal descending: the requested
        // order is what ends up in the file.
        let mut patches: Vec<(usize, usize, String, usize)> = Vec::new();
        for (ordinal, op) in ops.iter().enumerate() {
            let (start, end, text) = self.resolve(op)?;
            patches.push((start, end, text, ordinal));
        }
        patches.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.cmp(&a.1)).then(b.3.cmp(&a.3)));
        let mut guard = usize::MAX;
        let mut deleting = false;
        for (start, end, _, ordinal) in &mut patches {
            let delete = matches!(ops[*ordinal], Rewrite::Delete { .. });
            // A last child beside its parent's ')' takes its leading
            // newline. The previous whole-line child normally takes that
            // same newline at its end. Undo a run of appended children by
            // giving each its own leading newline, just as for one child.
            if delete && deleting && *end > guard && *end - guard == 1
                && self.bytes[guard] == b'\n' && *start > 0 && self.bytes[*start - 1] == b'\n'
            {
                *start -= 1;
                *end -= 1;
            }
            deleting = delete;
            if *end > guard {
                return Err(format!(
                    "{}: overlapping rewrites at bytes {start}..{end}",
                    self.file
                ));
            }
            guard = *start;
        }
        let original = std::mem::take(&mut self.bytes);
        let mut next = original.clone();
        for (start, end, text, _) in &patches {
            next.splice(*start..*end, text.bytes());
        }
        match Source::parse(&self.file, &next) {
            Ok(parsed) => {
                *self = parsed;
                Ok(())
            }
            Err(why) => {
                self.bytes = original;
                Err(format!(
                    "{}: rewrite produced unreadable bytes: {why}",
                    self.file
                ))
            }
        }
    }

    fn resolve(&self, op: &Rewrite) -> Result<(usize, usize, String)> {
        match op {
            Rewrite::Replace { node, with } => {
                let span = self
                    .span(*node)
                    .ok_or_else(|| format!("{}: no node {node} to replace", self.file))?;
                let indent = self.indent_of(span.start);
                Ok((span.start, span.end, write_at(with, &indent)))
            }
            Rewrite::Delete { node } => {
                let span = self
                    .span(*node)
                    .ok_or_else(|| format!("{}: no node {node} to delete", self.file))?;
                let line_start = self.line_start(span.start);
                // The node starts its own line when only indentation precedes it.
                let owns_line_start = self.bytes[line_start..span.start]
                    .iter()
                    .all(|b| matches!(b, b' ' | b'\t'));
                let mut after = span.end;
                while after < self.bytes.len() && matches!(self.bytes[after], b' ' | b'\t' | b'\r')
                {
                    after += 1;
                }
                let ends_the_line = after < self.bytes.len() && self.bytes[after] == b'\n';
                // Nothing follows on the line but the closing parentheses of the
                // node's ancestors, which is where an appended last child sits.
                let only_closers_follow = self.bytes[span.end..]
                    .iter()
                    .take_while(|b| **b != b'\n')
                    .all(|b| *b == b')');
                if owns_line_start && ends_the_line {
                    // Drop the whole line, newline included.
                    Ok((line_start, after + 1, String::new()))
                } else if owns_line_start && only_closers_follow && line_start > 0 {
                    // Drop the newline that opened the line along with it, so
                    // removing a construct exactly reverses appending one.
                    Ok((line_start - 1, span.end, String::new()))
                } else {
                    let mut start = span.start;
                    while start > line_start && matches!(self.bytes[start - 1], b' ' | b'\t') {
                        start -= 1;
                    }
                    Ok((start, span.end, String::new()))
                }
            }
            Rewrite::Append { parent, node } => {
                let span = self
                    .span(*parent)
                    .ok_or_else(|| format!("{}: no node {parent} to append to", self.file))?;
                let target = self
                    .node(*parent)
                    .ok_or_else(|| format!("{}: no node {parent} to append to", self.file))?;
                if target.head().is_none() {
                    return Err(format!(
                        "{}: cannot append to {} because it is not a list with a head symbol",
                        self.file,
                        self.where_is(*parent)
                    ));
                }
                if span.end == 0 || self.bytes[span.end - 1] != b')' {
                    return Err(format!(
                        "{}: list at {} does not end in a parenthesis",
                        self.file,
                        self.where_is(*parent)
                    ));
                }
                let indent = self.child_indent(*parent);
                Ok((
                    span.end - 1,
                    span.end - 1,
                    format!("\n{}", write_at(node, &indent)),
                ))
            }
        }
    }

    fn line_start(&self, offset: usize) -> usize {
        self.bytes[..offset]
            .iter()
            .rposition(|b| *b == b'\n')
            .map(|i| i + 1)
            .unwrap_or(0)
    }
    fn indent_of(&self, offset: usize) -> String {
        let start = self.line_start(offset);
        let prefix = &self.bytes[start..offset];
        if prefix.iter().all(|b| matches!(b, b' ' | b'\t')) {
            String::from_utf8_lossy(prefix).into_owned()
        } else {
            String::new()
        }
    }
    /// Indentation new children of `parent` should use: the indentation of the
    /// parent's first child that owns its line, else the parent's own plus two
    /// spaces.
    fn child_indent(&self, parent: usize) -> String {
        for child in self.children(parent) {
            if let Some(span) = self.span(child) {
                let indent = self.indent_of(span.start);
                if !indent.is_empty() {
                    return indent;
                }
            }
        }
        let own = self
            .span(parent)
            .map(|s| self.indent_of(s.start))
            .unwrap_or_default();
        format!("{own}  ")
    }
}

/// Serialize a subtree on one line, prefixed by `indent`.
pub fn write_at(node: &Node, indent: &str) -> String {
    let mut out = String::from(indent);
    write_into(node, &mut out);
    out
}
/// Serialize a subtree on one line.
pub fn write(node: &Node) -> String {
    let mut out = String::new();
    write_into(node, &mut out);
    out
}
fn write_into(node: &Node, out: &mut String) {
    match node {
        Node::Atom(atom) => match atom {
            Atom::Symbol(t) | Atom::Number(t) => out.push_str(t),
            Atom::String(t) => {
                out.push('"');
                for c in t.chars() {
                    match c {
                        '"' => out.push_str("\\\""),
                        '\\' => out.push_str("\\\\"),
                        '\n' => out.push_str("\\n"),
                        '\r' => out.push_str("\\r"),
                        '\t' => out.push_str("\\t"),
                        other => out.push(other),
                    }
                }
                out.push('"');
            }
        },
        Node::List(items) => {
            out.push('(');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(' ');
                }
                write_into(item, out);
            }
            out.push(')');
        }
    }
}

struct Reader<'a> {
    file: &'a str,
    bytes: &'a [u8],
    pos: usize,
    nodes: usize,
    spans: Vec<Location>,
}
impl Reader<'_> {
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
    fn claim(&mut self, parent: usize, ordinal: usize) -> Result<usize> {
        self.nodes += 1;
        if self.nodes > MAX_NODES {
            return Err(self.fault(self.pos, "node count limit reached"));
        }
        self.spans.push(Location {
            start: self.pos as u32,
            end: self.pos as u32,
            parent: parent as u32,
            ordinal: ordinal as u32,
            after: self.nodes as u32,
        });
        Ok(self.spans.len() - 1)
    }
    fn node(&mut self, depth: usize, parent: usize, ordinal: usize) -> Result<Node> {
        if depth > MAX_DEPTH {
            return Err(self.fault(self.pos, "nesting depth limit reached"));
        }
        let start = self.pos;
        let Some(&first) = self.bytes.get(self.pos) else {
            return Err(self.fault(self.pos, "expected an atom or a list, found end of input"));
        };
        match first {
            b'(' => {
                let me = self.claim(parent, ordinal)?;
                self.pos += 1;
                let mut items = Vec::new();
                loop {
                    self.skip_space();
                    match self.bytes.get(self.pos) {
                        Some(b')') => {
                            self.pos += 1;
                            break;
                        }
                        None => {
                            return Err(self.fault(start, "unterminated list"));
                        }
                        Some(_) => items.push(self.node(depth + 1, me, items.len())?),
                    }
                }
                self.spans[me].end = self.pos as u32;
                self.spans[me].after = self.nodes as u32;
                Ok(Node::List(items))
            }
            b')' => Err(self.fault(self.pos, "unbalanced closing parenthesis")),
            b'"' => {
                let me = self.claim(parent, ordinal)?;
                self.pos += 1;
                let mut text = String::new();
                loop {
                    let Some(&c) = self.bytes.get(self.pos) else {
                        return Err(self.fault(start, "unterminated quoted string"));
                    };
                    self.pos += 1;
                    match c {
                        b'"' => break,
                        b'\\' => {
                            let Some(&esc) = self.bytes.get(self.pos) else {
                                return Err(self.fault(self.pos, "unterminated escape"));
                            };
                            self.pos += 1;
                            text.push(match esc {
                                b'"' => '"',
                                b'\\' => '\\',
                                b'n' => '\n',
                                b'r' => '\r',
                                b't' => '\t',
                                other => {
                                    return Err(self.fault(
                                        self.pos - 1,
                                        &format!(
                                            "escape \\{} is outside the supported KiCad set (\\\" \\\\ \\n \\r \\t)",
                                            other as char
                                        ),
                                    ));
                                }
                            });
                        }
                        _ => {
                            // Re-assemble multi-byte UTF-8 from the raw bytes.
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
                            let decoded = std::str::from_utf8(slice)
                                .map_err(|_| self.fault(lead, "malformed UTF-8 in string"))?;
                            text.push_str(decoded);
                        }
                    }
                    if text.len() > MAX_ATOM {
                        return Err(self.fault(start, "atom length limit reached"));
                    }
                }
                self.spans[me].end = self.pos as u32;
                self.spans[me].after = self.nodes as u32;
                Ok(Node::Atom(Atom::String(text)))
            }
            _ => {
                let me = self.claim(parent, ordinal)?;
                while self.pos < self.bytes.len() {
                    let c = self.bytes[self.pos];
                    if c.is_ascii_whitespace() || matches!(c, b'(' | b')' | b'"') {
                        break;
                    }
                    self.pos += 1;
                }
                let raw = &self.bytes[start..self.pos];
                if raw.len() > MAX_ATOM {
                    return Err(self.fault(start, "atom length limit reached"));
                }
                let text = std::str::from_utf8(raw)
                    .map_err(|_| self.fault(start, "malformed UTF-8 in symbol"))?
                    .to_string();
                self.spans[me].end = self.pos as u32;
                self.spans[me].after = self.nodes as u32;
                let numeric = looks_numeric(&text);
                Ok(Node::Atom(if numeric {
                    Atom::Number(text)
                } else {
                    Atom::Symbol(text)
                }))
            }
        }
    }
}

/// Whether a bare token reads as a KiCad number. Only the spelling matters; the
/// text is kept either way.
fn looks_numeric(text: &str) -> bool {
    let body = text
        .strip_prefix('-')
        .or_else(|| text.strip_prefix('+'))
        .unwrap_or(text);
    if body.is_empty() {
        return false;
    }
    let (whole, frac) = body.split_once('.').unwrap_or((body, ""));
    if whole.is_empty() && frac.is_empty() {
        return false;
    }
    whole.bytes().all(|c| c.is_ascii_digit()) && frac.bytes().all(|c| c.is_ascii_digit())
}
