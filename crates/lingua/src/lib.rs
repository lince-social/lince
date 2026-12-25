pub mod expression;
pub mod extension;
pub mod grammar;
pub mod instinct;
mod projection;
pub mod requirements;
use std::{
    borrow::Cow,
    collections::{BTreeMap, HashMap, HashSet, VecDeque},
    fmt::Write as _,
    fs,
    path::{Path, PathBuf},
};

use ast::{Declaration, Document};
use grammar::grammar as ast;
pub use projection::{project, validate_projection};
use rust_sitter::tree_sitter::{Node, Tree};
use sha2::{Digest, Sha256};

pub const EXTENSION: &str = "lingua";

pub const LINCE_RECORDS: &str = "institute/trails/Lince.lingua";
pub const STATE_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectedDocument {
    pub imports: Vec<ProjectedImport>,
    pub records: Vec<ProjectedRecord>,
    pub frequencies: Vec<ProjectedFrequency>,
    pub rules: Vec<ProjectedRule>,
    pub extensions: Vec<ProjectedExtension>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectedImport {
    pub target: String,
    pub locations: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ProjectedExtension {
    pub target_slug: String,
    pub target_uid: Option<String>,
    pub namespace: String,
    pub fields: serde_json::Value,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ProjectedRecord {
    pub uid: String,
    pub slug: Option<String>,
    pub head: String,
    pub body: String,
    pub quantity: Option<(String, Option<String>)>,
    pub assertions: Vec<ProjectedAssertion>,
}

impl ProjectedRecord {
    pub fn command_source(&self) -> Result<Option<&str>, Diagnostic> {
        let identity = self
            .assertions
            .iter()
            .find(|a| a.identity)
            .map(|a| a.predicate.as_str());
        command_source(&self.body, identity)
    }
}

const COMMAND_FENCES: [&str; 3] = ["```", "~~~", "````"];
const COMMAND_BLOCK: &str = "lingua-command";
const NO_EOL: &str = " no-eol";

fn command_source<'a>(
    body: &'a str,
    identity: Option<&str>,
) -> Result<Option<&'a str>, Diagnostic> {
    if COMMAND_FENCES.iter().any(|fence| {
        body.strip_prefix(fence)
            .and_then(|rest| rest.split_once('\n'))
            .is_some_and(|(info, _)| info.strip_suffix(NO_EOL).unwrap_or(info) == COMMAND_BLOCK)
    }) {
        return fenced_source(body, COMMAND_BLOCK).map(Some);
    }
    if identity == Some("command") {
        return fenced_source(body, "lingua").map(Some);
    }
    Ok(None)
}

fn fenced_source<'a>(body: &'a str, language: &str) -> Result<&'a str, Diagnostic> {
    let body = body.strip_suffix('\n').unwrap_or(body);
    for fence in COMMAND_FENCES {
        if let Some((info, content)) = body.strip_prefix(fence).and_then(|s| s.split_once('\n'))
            && let Some(code) = content.strip_suffix(fence)
            && (code.is_empty() || code.ends_with('\n'))
            && !code.contains(fence)
        {
            if info == language {
                return Ok(code);
            }
            if info.strip_suffix(NO_EOL) == Some(language)
                && let Some(source) = code.strip_suffix('\n')
            {
                return Ok(source);
            }
        }
    }
    Err(diagnostic(format!(
        "A Command Record needs one fenced {language} code block"
    )))
}

pub fn command_in_file(document: &Document) -> Result<Option<&str>, Diagnostic> {
    let [Declaration::Record(record)] = document.declarations.as_slice() else {
        return Ok(None);
    };
    let identity = record
        .header
        .rest
        .iter()
        .find_map(|field| match &field.field {
            ast::RecordField::Identity(id) => Some(id.predicate.0.as_str()),
            _ => None,
        });
    let body = record.description.as_ref().map_or("", |d| d.0.as_str());
    command_source(body, identity)
}

#[derive(Debug)]
pub struct Program<'a> {
    pub document: Document,
    pub offset: usize,
    pub source: &'a str,
    file: &'a str,
}

pub fn parse_program(file: &str, unwrap_command: bool) -> Result<Program<'_>, ParseError> {
    let (document, tree) = parse_with_tree(file)?;
    if unwrap_command && let Some(script) = command_in_file(&document)? {
        let mut records = Vec::new();
        nodes(tree.root_node(), "Record", &mut records);
        let description = records
            .first()
            .and_then(|record| record.child_by_field_name("description"))
            .ok_or_else(|| diagnostic("Missing Command description source location"))?;
        let body = description.start_byte() + 1;
        let opening = file[body..description.end_byte()]
            .find('\n')
            .ok_or_else(|| diagnostic("Missing Command opening fence"))?;
        let offset = body + opening + 1;
        let source = file
            .get(offset..offset + script.len())
            .filter(|text| *text == script)
            .ok_or_else(|| diagnostic("Command source location differs from its description"))?;
        let (document, _) = parse_with_tree(source).map_err(|mut error| {
            error.offset = Some(offset + error.offset());
            error
        })?;
        return Ok(Program {
            file,
            document,
            source,
            offset,
        });
    }
    Ok(Program {
        file,
        document,
        source: file,
        offset: 0,
    })
}

impl Program<'_> {
    pub fn formatted(&self) -> Result<String, Diagnostic> {
        let mut code = format(&self.document);
        if self.offset == 0 {
            return Ok(code);
        }
        if !self.source.ends_with('\n') && code.ends_with('\n') {
            code.pop();
        }
        let mut output = self.file.to_owned();
        output.replace_range(self.offset..self.offset + self.source.len(), &code);
        if command_in_file(&parse(&output)?)? != Some(&code) {
            return Err(diagnostic(
                "The formatted script would change its surrounding Record",
            ));
        }
        Ok(output)
    }
}

pub fn command_body(source: &str, assertions: &[ProjectedAssertion]) -> Result<String, Diagnostic> {
    let language = if assertions
        .iter()
        .any(|a| a.identity && a.predicate == "command")
    {
        "lingua"
    } else {
        COMMAND_BLOCK
    };
    let fence = COMMAND_FENCES
        .into_iter()
        .find(|s| !source.contains(s))
        .ok_or_else(|| diagnostic("Command source contains all supported code block delimiters"))?;
    let (suffix, newline) = if source.is_empty() || source.ends_with('\n') {
        ("", "")
    } else {
        (NO_EOL, "\n")
    };
    Ok(format!(
        "{fence}{language}{suffix}\n{source}{newline}{fence}\n"
    ))
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ProjectedAssertion {
    pub object_uri: Option<String>,
    pub predicate: String,
    pub identity: bool,
    pub object_slug: Option<String>,
    pub object_uid: Option<String>,
    pub quantity: Option<String>,
    pub unit: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ProjectedFrequency {
    pub uid: String,
    pub slug: String,
    pub head: String,
    pub quantity: i64,
    pub every: (u32, String),
    pub timezone: String,
    pub next_at: String,
    pub definition: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ProjectedRule {
    pub uid: String,
    pub slug: String,
    pub quantity: i64,
    pub frequency_slug: String,
    pub frequency_uid: Option<String>,
    pub record_slug: String,
    pub record_uid: Option<String>,
    pub condition: Option<String>,
    pub gate: Option<String>,
    pub carry: Option<String>,
    pub consequences_json: String,
    pub cadence: Option<String>,
    pub anchor_at: Option<String>,
    pub note: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    pub path: Option<PathBuf>,
    pub message: String,
}

impl std::fmt::Display for Diagnostic {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if let Some(path) = &self.path {
            write!(formatter, "{}: {}", path.display(), self.message)
        } else {
            formatter.write_str(&self.message)
        }
    }
}

impl std::error::Error for Diagnostic {}

#[derive(Debug)]
pub struct ParseError {
    offset: Option<usize>,
    pub message: String,
}

impl ParseError {
    pub fn offset(&self) -> usize {
        self.offset.unwrap_or_default()
    }

    fn diagnostic(self, source: &str) -> Diagnostic {
        let Some(offset) = self.offset else {
            return diagnostic(self.message);
        };
        let before = &source[..offset];
        let line = before.matches('\n').count() + 1;
        let column = before.rsplit('\n').next().unwrap_or("").chars().count() + 1;
        diagnostic(format!("{} at line {line}, column {column}", self.message))
    }
}

impl From<Diagnostic> for ParseError {
    fn from(error: Diagnostic) -> Self {
        Self {
            offset: None,
            message: error.message,
        }
    }
}

pub fn parse(source: &str) -> Result<Document, Diagnostic> {
    parse_with_tree(source)
        .map(|(document, _)| document)
        .map_err(|error| error.diagnostic(source))
}

fn nodes<'tree>(node: Node<'tree>, kind: &str, output: &mut Vec<Node<'tree>>) {
    if node.kind() == kind {
        output.push(node);
        return;
    }
    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        nodes(child, kind, output);
    }
}

fn parse_with_tree(source: &str) -> Result<(Document, Tree), ParseError> {
    if source.len() > 16 * 1024 * 1024 {
        return Err(diagnostic("Lingua document exceeds 16 MiB").into());
    }
    let tree = syntax_tree(source)?;
    let document = extract_document(source, &tree);
    validate_record_boundaries(&document)?;
    extension::validate(&document)?;
    Ok((document, tree))
}

pub(crate) fn parse_syntax(source: &str) -> Result<Document, Diagnostic> {
    syntax_tree(source)
        .map(|tree| extract_document(source, &tree))
        .map_err(|error| error.diagnostic(source))
}

fn extract_document(source: &str, tree: &Tree) -> Document {
    <Document as rust_sitter::Extract<Document>>::extract(
        Some(tree.root_node()),
        source.as_bytes(),
        0,
        None,
    )
}

fn syntax_tree(source: &str) -> Result<Tree, ParseError> {
    let mut parser = rust_sitter::tree_sitter::Parser::new();
    parser
        .set_language(&ast::language())
        .map_err(|error| diagnostic(error.to_string()))?;
    let tree = parser
        .parse(source, None)
        .ok_or_else(|| diagnostic("Parsing was cancelled"))?;
    let root = tree.root_node();
    let mut cursor = root.walk();
    let mut depth = 0usize;
    let mut nodes = 0usize;
    loop {
        nodes += 1;
        if depth > 512 || nodes > 1_000_000 {
            return Err(diagnostic("Syntax nesting or node limit exceeded").into());
        }
        let node = cursor.node();
        if matches!(node.kind(), "Text" | "ConceptName" | "ExtensionText") {
            let text = &source[node.start_byte()..node.end_byte()];
            if text.starts_with('"') && serde_json::from_str::<String>(text).is_err() {
                return Err(ParseError {
                    offset: Some(node.start_byte()),
                    message: "Invalid quoted text or escape sequence".into(),
                });
            }
        }
        if node.is_error() || node.is_missing() {
            return Err(ParseError {
                offset: Some(node.start_byte()),
                message: format!("Invalid or missing {}", node.kind()),
            });
        }
        if cursor.goto_first_child() {
            depth += 1;
            continue;
        }
        loop {
            if cursor.goto_next_sibling() {
                break;
            }
            if !cursor.goto_parent() {
                if root.has_error() {
                    return Err(diagnostic("Invalid or missing syntax").into());
                }
                drop(cursor);
                return Ok(tree);
            }
            depth -= 1;
        }
    }
}

fn validate_record_boundaries(document: &Document) -> Result<(), Diagnostic> {
    for declaration in &document.declarations {
        let Declaration::Record(record) = declaration else {
            continue;
        };
        let title = record.title.value();
        match (record.opening.uid(), record.closing.uid()) {
            (None, None) => {}
            (Some(opening), Some(closing)) if opening == closing => {}
            (Some(opening), Some(closing)) => {
                return Err(diagnostic(format!(
                    "Record `{title}` opens with uid `{opening}` but closes with `{closing}`"
                )));
            }
            (Some(uid), None) => {
                return Err(diagnostic(format!(
                    "Record `{title}` opens with uid `{uid}` but its closing boundary has none"
                )));
            }
            (None, Some(uid)) => {
                return Err(diagnostic(format!(
                    "Record `{title}` closes with uid `{uid}` but its opening boundary has none"
                )));
            }
        }
    }
    Ok(())
}

pub fn parse_path(path: &Path) -> Result<Document, Diagnostic> {
    let source = fs::read_to_string(path).map_err(|error| Diagnostic {
        path: Some(path.to_path_buf()),
        message: error.to_string(),
    })?;
    parse(&source).map_err(|mut error| {
        error.path = Some(path.to_path_buf());
        error
    })
}

pub fn format(document: &Document) -> String {
    let mut output = String::new();
    for (index, declaration) in document.declarations.iter().enumerate() {
        if index != 0 {
            output.push('\n');
        }
        match declaration {
            Declaration::Import(value) => {
                write!(
                    output,
                    "Import {}",
                    if value.target.is_uri() {
                        quoted(value.target.value())
                    } else {
                        format!("@{}", value.target.value())
                    }
                )
                .expect("writing to a String cannot fail");
                if let Some(locations) = &value.locations {
                    let values = locations
                        .values
                        .iter()
                        .map(|value| quoted(&value.value.0))
                        .collect::<Vec<_>>()
                        .join(", ");
                    write!(output, " from [{values}]").expect("writing to a String cannot fail");
                }
                output.push('\n');
            }
            Declaration::Record(record) => format_record(&mut output, record),
            Declaration::Frequency(frequency) => format_frequency(&mut output, frequency),
            Declaration::Karma(karma) => format_karma(&mut output, karma),
            Declaration::Extension(value) => extension::format_ast(&mut output, value),
            Declaration::Statement(value) => output.push_str(&expression::statement(value)),
        }
    }
    output
}

pub fn canonicalize(source: &str) -> Result<String, Diagnostic> {
    parse(source).map(|document| format(&document))
}

pub fn render_record(record: &ProjectedRecord) -> Result<String, Diagnostic> {
    let quantity = record
        .quantity
        .as_ref()
        .ok_or_else(|| diagnostic("A printed Record needs a quantity"))?;
    let subject = format!(
        "{}{}{}",
        record
            .slug
            .as_ref()
            .map(|slug| format!("@{slug}: "))
            .unwrap_or_default(),
        quantity.0,
        quantity
            .1
            .as_ref()
            .map(|unit| format!(" @{unit}"))
            .unwrap_or_default()
    );
    let source = format!("Record ({subject}) {{ {}\n}} {}\n", record.uid, record.uid);
    let output = set_record_runtime(
        &source,
        &record.uid,
        &record.head,
        &record.body,
        &quantity.0,
        &record.assertions,
    )?;
    parse(&output)?;
    Ok(output)
}

pub fn render_rule(rule: &ProjectedRule) -> Result<String, Diagnostic> {
    let cadence = rule
        .cadence
        .as_ref()
        .map(|value| format!("cadence {}\n", quoted(value)))
        .unwrap_or_default();
    let anchor = rule
        .anchor_at
        .as_ref()
        .map(|value| format!("anchor_at {value}\n"))
        .unwrap_or_default();
    let source = format!(
        "Karma exported {{ Rules {{ Rule {} {{ {cadence}{anchor} }} ^{} }} }}",
        rule.slug, rule.uid
    );
    let condition = rule.condition.as_ref().map(|value| {
        (
            value.as_str(),
            rule.gate.as_deref().unwrap_or("> 0"),
            rule.carry.as_deref().unwrap_or("zero"),
        )
    });
    let output = set_rule_runtime(
        &source,
        &rule.uid,
        rule.quantity,
        &rule.frequency_slug,
        rule.frequency_uid.as_deref().unwrap_or(""),
        &rule.record_slug,
        rule.record_uid.as_deref().unwrap_or(""),
        condition,
        &rule.consequences_json,
        rule.note.as_deref(),
    )?;
    parse(&output)?;
    Ok(output)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MintedUid {
    pub kind: &'static str,
    pub name: String,
    pub uid: String,
}

pub fn ensure_uids(source: &str) -> Result<(String, Vec<MintedUid>), Diagnostic> {
    let mut document = parse(source)?;
    let mut missing = Vec::new();
    let mut ordinal = 0usize;
    for declaration in &mut document.declarations {
        match declaration {
            Declaration::Record(record) if record.opening.uid().is_none() => {
                let name = record
                    .header
                    .subject
                    .slug()
                    .map(str::to_string)
                    .unwrap_or_else(|| record.title.value());
                let identity = minted(source, "Record", "r", &name, ordinal);
                ordinal += 1;
                record.opening = ast::RecordOpening::identified(identity.uid.clone());
                record.closing = ast::RecordClosing::identified(identity.uid.clone());
                missing.push(identity);
            }
            Declaration::Frequency(frequency) if frequency.uid.is_none() => {
                let identity = minted(source, "Frequency", "r", &frequency.opening.0, ordinal);
                ordinal += 1;
                frequency.uid = Some(ast::Uid::new(identity.uid.clone()));
                missing.push(identity);
            }
            Declaration::Karma(karma) => {
                for rule in &mut karma.rules.rules {
                    if rule.uid.is_none() {
                        let identity = minted(source, "Rule", "rec", &rule.name.0, ordinal);
                        ordinal += 1;
                        rule.uid = Some(ast::Uid::new(identity.uid.clone()));
                        missing.push(identity);
                    }
                }
            }
            _ => {}
        }
    }
    Ok((format(&document), missing))
}

pub fn bind_reference_uids(
    source: &str,
    identities: &BTreeMap<String, String>,
) -> Result<String, Diagnostic> {
    use ast::{RecordField, RuleField};
    let document = parse(source)?;
    for declaration in &document.declarations {
        match declaration {
            Declaration::Record(record) => {
                for item in &record.header.rest {
                    let RecordField::Assertion(assertion) = &item.field else {
                        continue;
                    };
                    if let Some(ast::AssertionTail::Link(link)) = &assertion.tail {
                        require_reference(&link.target, identities)?;
                    }
                }
            }
            Declaration::Karma(karma) => {
                for rule in &karma.rules.rules {
                    for field in &rule.fields {
                        match field {
                            RuleField::Frequency(field) => {
                                require_reference(&field.value, identities)?
                            }
                            RuleField::Record(field) => {
                                require_reference(&field.value, identities)?
                            }
                            _ => {}
                        }
                    }
                }
            }
            Declaration::Import(_) | Declaration::Frequency(_) | Declaration::Statement(_) => {}
            Declaration::Extension(value) => require_reference(&value.target, identities)?,
        }
    }
    Ok(format(&document))
}

fn require_reference(
    reference: &ast::Reference,
    identities: &BTreeMap<String, String>,
) -> Result<(), Diagnostic> {
    if reference.is_uri() {
        return Ok(());
    }
    identities
        .get(reference.value())
        .ok_or_else(|| {
            diagnostic(format!(
                "reference slug `{}` does not resolve",
                reference.value()
            ))
        })
        .map(|_| ())
}

pub fn resolve_project_references(
    project: &mut ProjectedDocument,
    identities: &BTreeMap<String, String>,
) -> Result<(), Diagnostic> {
    for extension in &mut project.extensions {
        extension.target_uid = Some(
            identities
                .get(&extension.target_slug)
                .ok_or_else(|| {
                    diagnostic(format!(
                        "extension target `@{}` does not resolve",
                        extension.target_slug
                    ))
                })?
                .clone(),
        );
    }
    for record in &mut project.records {
        for assertion in &mut record.assertions {
            if let Some(slug) = &assertion.object_slug {
                assertion.object_uid = Some(
                    identities
                        .get(slug)
                        .ok_or_else(|| {
                            diagnostic(format!("reference slug `{slug}` does not resolve"))
                        })?
                        .clone(),
                );
            }
        }
    }
    for rule in &mut project.rules {
        if !rule.frequency_slug.is_empty() {
            rule.frequency_uid = Some(
                identities
                    .get(&rule.frequency_slug)
                    .ok_or_else(|| {
                        diagnostic(format!(
                            "reference slug `{}` does not resolve",
                            rule.frequency_slug
                        ))
                    })?
                    .clone(),
            );
        }
        rule.record_uid = Some(
            identities
                .get(&rule.record_slug)
                .ok_or_else(|| {
                    diagnostic(format!(
                        "reference slug `{}` does not resolve",
                        rule.record_slug
                    ))
                })?
                .clone(),
        );
    }
    Ok(())
}

fn minted(source: &str, kind: &'static str, prefix: &str, name: &str, ordinal: usize) -> MintedUid {
    const ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
    let digest = Sha256::digest(format!("{kind}\0{name}\0{ordinal}\0{source}").as_bytes());
    let mut body = String::with_capacity(26);
    for index in 0..26 {
        let bit = index * 5;
        let byte = bit / 8;
        let offset = bit % 8;
        let pair = (u16::from(digest[byte]) << 8) | u16::from(digest[byte + 1]);
        let value = ((pair >> (11 - offset)) & 0x1f) as usize;
        body.push(ALPHABET[value] as char);
    }
    MintedUid {
        kind,
        name: name.to_string(),
        uid: format!("{prefix}_{body}"),
    }
}

fn required<T>(value: Option<T>, declaration: &str, field: &str) -> Result<T, Diagnostic> {
    value.ok_or_else(|| diagnostic(format!("`{declaration}` needs `{field}`")))
}

fn typed_uid<'a>(value: &'a str, prefix: &str, declaration: &str) -> Result<&'a str, Diagnostic> {
    let prefix = match prefix {
        "freq" if value.starts_with("r_") => "r",
        "rule" if value.starts_with("rec_") => "rec",
        prefix => prefix,
    };
    if uid_shape(value, prefix) {
        Ok(value)
    } else {
        Err(diagnostic(format!(
            "`{declaration}` needs a `{prefix}_` uid with 26 Crockford characters"
        )))
    }
}

fn uid_shape(value: &str, prefix: &str) -> bool {
    const ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
    value
        .strip_prefix(prefix)
        .and_then(|rest| rest.strip_prefix('_'))
        .is_some_and(|body| body.len() == 26 && body.bytes().all(|byte| ALPHABET.contains(&byte)))
}

fn checked_slug<'a>(value: &'a str, declaration: &str) -> Result<&'a str, Diagnostic> {
    let valid = !value.is_empty()
        && value.split('.').all(|segment| {
            !segment.is_empty()
                && segment
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
                && segment
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        });
    if valid {
        Ok(value)
    } else {
        Err(diagnostic(format!(
            "`{declaration}` has invalid slug `{value}`"
        )))
    }
}

fn diagnostic(message: impl Into<String>) -> Diagnostic {
    Diagnostic {
        path: None,
        message: message.into(),
    }
}

pub fn set_frequency_next_at(
    source: &str,
    uid: &str,
    expected: &str,
    next: &str,
) -> Result<String, Diagnostic> {
    use ast::FrequencyField;
    let mut document = parse(source)?;
    for declaration in &mut document.declarations {
        let Declaration::Frequency(frequency) = declaration else {
            continue;
        };
        if frequency.uid.as_ref().map(ast::Uid::value).as_deref() != Some(uid) {
            continue;
        }
        let current = frequency
            .fields
            .iter_mut()
            .find_map(|field| match field {
                FrequencyField::NextAt(value) => Some(&mut value.value.0),
                _ => None,
            })
            .ok_or_else(|| diagnostic(format!("Frequency `{uid}` has no next_at")))?;
        if current != expected {
            return Err(diagnostic(format!(
                "Frequency `{uid}` next_at changed from expected `{expected}` to `{current}`"
            )));
        }
        *current = next.to_string();
        return Ok(format(&document));
    }
    Err(diagnostic(format!("no Frequency has uid `{uid}`")))
}

pub fn set_frequency_runtime(
    source: &str,
    uid: &str,
    head: &str,
    quantity: i64,
    every: (u32, &str),
    timezone: &str,
    next_at: &str,
) -> Result<String, Diagnostic> {
    use ast::FrequencyField;
    let mut document = parse(source)?;
    for declaration in &mut document.declarations {
        let Declaration::Frequency(frequency) = declaration else {
            continue;
        };
        if frequency.uid.as_ref().map(ast::Uid::value).as_deref() != Some(uid) {
            continue;
        }
        let mut found_quantity = false;
        let mut found_next = false;
        for field in &mut frequency.fields {
            match field {
                FrequencyField::Title(value) => value.value.0 = head.to_string(),
                FrequencyField::Quantity(value) => {
                    value.value.0 = quantity.to_string();
                    found_quantity = true;
                }
                FrequencyField::NextAt(value) => {
                    value.value.0 = next_at.to_string();
                    found_next = true;
                }
                FrequencyField::Every(value) => {
                    value.count.0 = every.0.to_string();
                    value.unit.0 = every.1.to_string();
                }
                FrequencyField::Timezone(value) => value.value.0 = timezone.to_string(),
                FrequencyField::Definition(_) => {}
            }
        }
        if !found_quantity || !found_next {
            return Err(diagnostic(format!(
                "Frequency `{uid}` lacks runtime fields"
            )));
        }
        return Ok(format(&document));
    }
    Err(diagnostic(format!("no Frequency has uid `{uid}`")))
}

#[allow(
    clippy::too_many_arguments,
    reason = "The runtime transition takes the persisted rule identity, state, and audit context separately"
)]
pub fn set_rule_runtime(
    source: &str,
    uid: &str,
    quantity: i64,
    frequency_slug: &str,
    frequency_uid: &str,
    record_slug: &str,
    record_uid: &str,
    condition: Option<(&str, &str, &str)>,
    consequences: &str,
    note: Option<&str>,
) -> Result<String, Diagnostic> {
    use ast::RuleField;
    let mut document = parse(source)?;
    for declaration in &mut document.declarations {
        let Declaration::Karma(karma) = declaration else {
            continue;
        };
        for rule in &mut karma.rules.rules {
            if rule.uid.as_ref().map(ast::Uid::value).as_deref() != Some(uid) {
                continue;
            }
            rule.fields
                .retain(|field| matches!(field, RuleField::Cadence(_) | RuleField::AnchorAt(_)));
            rule.fields.push(RuleField::quantity(quantity));
            let _ = (frequency_uid, record_uid);
            if !frequency_slug.is_empty() {
                rule.fields
                    .push(RuleField::frequency(frequency_slug.to_string()));
            }
            rule.fields.push(RuleField::record(record_slug.to_string()));
            if let Some((source, gate, carry)) = condition {
                rule.fields.push(RuleField::condition(source.to_string()));
                rule.fields.push(RuleField::gate(gate.to_string()));
                rule.fields.push(RuleField::carry(carry.to_string()));
            }
            rule.fields
                .push(RuleField::consequences(consequences.to_string()));
            if let Some(note) = note {
                rule.fields.push(RuleField::note(note.to_string()));
            }
            return Ok(format(&document));
        }
    }
    Err(diagnostic(format!("no Rule has uid `{uid}`")))
}

pub fn set_record_runtime(
    source: &str,
    uid: &str,
    head: &str,
    body: &str,
    quantity: &str,
    assertions: &[ProjectedAssertion],
) -> Result<String, Diagnostic> {
    let mut document = parse(source)?;
    for declaration in &mut document.declarations {
        let Declaration::Record(record) = declaration else {
            continue;
        };
        if record.opening.uid() != Some(uid) {
            continue;
        }
        update_record_runtime(record, head, body, quantity, assertions);
        return Ok(format(&document));
    }
    Err(diagnostic(format!("no Record has uid `{uid}`")))
}

pub fn update_record_runtime(
    record: &mut ast::Record,
    head: &str,
    body: &str,
    quantity: &str,
    assertions: &[ProjectedAssertion],
) {
    use ast::RecordField;
    record.title.set(head);
    record.description =
        (!body.is_empty()).then(|| ast::Description(encode_description_boundaries(body)));
    record.header.subject.quantity_mut().value.0 = quantity.to_string();
    let mut comments = HashMap::<String, VecDeque<ast::Comment>>::new();
    for item in record.header.rest.drain(..) {
        if let Some(comment) = item.comment {
            comments
                .entry(record_field_key(&item.field))
                .or_default()
                .push_back(comment);
        }
    }
    for assertion in assertions {
        let field = if assertion.identity {
            RecordField::identity(assertion.predicate.clone())
        } else if let Some(uri) = &assertion.object_uri {
            let mut field = RecordField::link(
                assertion.predicate.clone(),
                String::new(),
                assertion.quantity.clone(),
                assertion.unit.clone(),
            );
            if let RecordField::Assertion(value) = &mut field
                && let Some(ast::AssertionTail::Link(link)) = &mut value.tail
            {
                link.target = ast::Reference::uri(uri.clone());
            }
            field
        } else if let Some(slug) = &assertion.object_slug {
            RecordField::link(
                assertion.predicate.clone(),
                slug.clone(),
                assertion.quantity.clone(),
                assertion.unit.clone(),
            )
        } else if let Some(quantity) = &assertion.quantity {
            RecordField::amount(
                assertion.predicate.clone(),
                quantity.clone(),
                assertion.unit.clone(),
            )
        } else {
            RecordField::assertion(assertion.predicate.clone())
        };
        let mut item = ast::RecordHeaderRest::new(field);
        if !comments.is_empty() {
            let key = record_field_key(&item.field);
            item.comment = comments.get_mut(&key).and_then(VecDeque::pop_front);
        }
        record.header.rest.push(item);
    }
}

fn record_field_key(field: &ast::RecordField) -> String {
    use ast::RecordField;
    match field {
        RecordField::Identity(value) => format!("identity:{}", value.predicate.0),
        RecordField::Assertion(value) => {
            let tail = match &value.tail {
                Some(ast::AssertionTail::Link(link)) => reference(&link.target),
                Some(ast::AssertionTail::Amount(_)) => "amount".to_string(),
                None => "assertion".to_string(),
            };
            format!("{}:{tail}", value.predicate.0)
        }
    }
}

pub fn check_project(root: &Path) -> Result<Vec<PathBuf>, Vec<Diagnostic>> {
    let paths = lingua_paths(root).map_err(|error| vec![error])?;
    let mut documents = Vec::with_capacity(paths.len());
    let mut errors = Vec::new();
    for path in &paths {
        match parse_path(path) {
            Ok(document) => documents.push((path, document)),
            Err(error) => errors.push(error),
        }
    }
    if !errors.is_empty() {
        return Err(errors);
    }

    let mut uids = BTreeMap::<String, &Path>::new();
    let mut slugs = BTreeMap::<String, &Path>::new();
    let mut references = Vec::<(String, &Path)>::new();
    for (path, document) in &documents {
        if document
            .declarations
            .iter()
            .any(|declaration| matches!(declaration, Declaration::Statement(_)))
        {
            validate_document(
                document,
                path,
                &mut BTreeMap::new(),
                &mut BTreeMap::new(),
                &mut Vec::new(),
                &mut errors,
            );
            continue;
        }
        validate_document(
            document,
            path,
            &mut uids,
            &mut slugs,
            &mut references,
            &mut errors,
        );
    }
    for (slug, path) in references {
        if !slugs.contains_key(&slug) && !uids.contains_key(&slug) {
            errors.push(Diagnostic {
                path: Some(path.to_path_buf()),
                message: format!("reference slug `{slug}` does not resolve"),
            });
        }
    }
    if errors.is_empty() {
        Ok(paths)
    } else {
        Err(errors)
    }
}

pub fn lingua_paths(root: &Path) -> Result<Vec<PathBuf>, Diagnostic> {
    if root.is_file() {
        return Ok(vec![root.to_path_buf()]);
    }
    let mut paths = Vec::new();
    collect_paths(root, root, &mut paths)?;
    paths.sort();
    Ok(paths)
}

fn collect_paths(root: &Path, path: &Path, output: &mut Vec<PathBuf>) -> Result<(), Diagnostic> {
    for entry in fs::read_dir(path).map_err(|error| Diagnostic {
        path: Some(path.to_path_buf()),
        message: error.to_string(),
    })? {
        let entry = entry.map_err(|error| Diagnostic {
            path: Some(path.to_path_buf()),
            message: error.to_string(),
        })?;
        let child = entry.path();
        if child.is_dir() {
            if child
                .strip_prefix(root)
                .ok()
                .and_then(|value| value.components().next())
                == Some(std::path::Component::Normal("state".as_ref()))
            {
                continue;
            }
            collect_paths(root, &child, output)?;
        } else if child.extension().and_then(|value| value.to_str()) == Some(EXTENSION) {
            output.push(child);
        }
    }
    Ok(())
}

fn insert_unique<'a>(
    values: &mut BTreeMap<String, &'a Path>,
    value: &str,
    path: &'a Path,
    kind: &str,
    errors: &mut Vec<Diagnostic>,
) {
    if let Some(first) = values.insert(value.to_string(), path) {
        errors.push(Diagnostic {
            path: Some(path.to_path_buf()),
            message: format!(
                "duplicate {kind} `{value}` (first declared in {})",
                first.display()
            ),
        });
    }
}

fn validate_document<'a>(
    document: &ast::Document,
    path: &'a Path,
    uids: &mut BTreeMap<String, &'a Path>,
    slugs: &mut BTreeMap<String, &'a Path>,
    references: &mut Vec<(String, &'a Path)>,
    errors: &mut Vec<Diagnostic>,
) {
    use ast::{FrequencyField, RecordField, RuleField};
    for declaration in &document.declarations {
        match declaration {
            Declaration::Import(_) | Declaration::Statement(_) => {}
            Declaration::Extension(value) => {
                references.push((value.target.value().to_owned(), path))
            }
            Declaration::Record(record) => {
                let title = record.title.value();
                let label = record.header.subject.slug().unwrap_or(&title);
                let identity_count = record
                    .header
                    .rest
                    .iter()
                    .filter(|item| matches!(&item.field, RecordField::Identity(_)))
                    .count();
                if identity_count > 1 {
                    errors.push(Diagnostic {
                        path: Some(path.to_path_buf()),
                        message: format!("`{label}` declares more than one identity assertion"),
                    });
                }
                if let Some(slug) = record.header.subject.slug() {
                    insert_unique(slugs, slug, path, "slug", errors);
                    if let Err(error) = checked_slug(slug, label) {
                        errors.push(Diagnostic {
                            path: Some(path.to_path_buf()),
                            message: error.message,
                        });
                    }
                }
                if title.is_empty() {
                    errors.push(Diagnostic {
                        path: Some(path.to_path_buf()),
                        message: "a Record title cannot be empty".to_string(),
                    });
                }
                if let Some(uid) = record.opening.uid() {
                    insert_unique(uids, uid, path, "uid", errors);
                    if let Err(error) = typed_uid(uid, "r", label) {
                        errors.push(Diagnostic {
                            path: Some(path.to_path_buf()),
                            message: error.message,
                        });
                    }
                }
                for item in &record.header.rest {
                    if let RecordField::Assertion(field) = &item.field
                        && let Some(ast::AssertionTail::Link(link)) = &field.tail
                        && !link.target.is_uri()
                    {
                        references.push((link.target.value().to_owned(), path));
                    }
                }
            }
            Declaration::Frequency(frequency) => {
                insert_unique(slugs, &frequency.opening.0, path, "slug", errors);
                if let Err(error) = checked_slug(&frequency.opening.0, &frequency.opening.0) {
                    errors.push(Diagnostic {
                        path: Some(path.to_path_buf()),
                        message: error.message,
                    });
                }
                let mut seen = HashSet::new();
                if let Some(uid) = &frequency.uid {
                    insert_unique(uids, &uid.value(), path, "uid", errors);
                    validate_typed_uid(path, &frequency.opening.0, uid, "freq", errors);
                }
                for field in &frequency.fields {
                    let key = match field {
                        FrequencyField::Title(_) => "title",
                        FrequencyField::Quantity(field) => {
                            validate_switch(path, &frequency.opening.0, &field.value.0, errors);
                            "quantity"
                        }
                        FrequencyField::Every(_) => "every",
                        FrequencyField::Timezone(_) => "timezone",
                        FrequencyField::NextAt(_) => "next_at",
                        FrequencyField::Definition(_) => "definition",
                    };
                    duplicate_field(path, &frequency.opening.0, key, &mut seen, errors);
                }
                require_fields(
                    path,
                    &frequency.opening.0,
                    &seen,
                    if seen.contains("definition") {
                        &["quantity", "definition"]
                    } else {
                        &["quantity", "every", "timezone", "next_at"]
                    },
                    errors,
                );
            }
            Declaration::Karma(karma) => {
                for rule in &karma.rules.rules {
                    insert_unique(slugs, &rule.name.0, path, "slug", errors);
                    if let Err(error) = checked_slug(&rule.name.0, &rule.name.0) {
                        errors.push(Diagnostic {
                            path: Some(path.to_path_buf()),
                            message: error.message,
                        });
                    }
                    let mut seen = HashSet::new();
                    if let Some(uid) = &rule.uid {
                        insert_unique(uids, &uid.value(), path, "uid", errors);
                        validate_typed_uid(path, &rule.name.0, uid, "rule", errors);
                    }
                    for field in &rule.fields {
                        let key = match field {
                            RuleField::Quantity(field) => {
                                validate_switch(path, &rule.name.0, &field.value.0, errors);
                                "quantity"
                            }
                            RuleField::Frequency(field) => {
                                if !field.value.is_uri() {
                                    references.push((field.value.value().to_owned(), path));
                                }
                                "frequency"
                            }
                            RuleField::Record(field) => {
                                if !field.value.is_uri() {
                                    references.push((field.value.value().to_owned(), path));
                                }
                                "record"
                            }
                            RuleField::Condition(_) => "condition",
                            RuleField::Gate(_) => "gate",
                            RuleField::Carry(_) => "carry",
                            RuleField::Consequences(_) => "consequences",
                            RuleField::Note(_) => "note",
                            RuleField::Cadence(_) => "cadence",
                            RuleField::AnchorAt(_) => "anchor_at",
                        };
                        duplicate_field(path, &rule.name.0, key, &mut seen, errors);
                    }
                    require_fields(
                        path,
                        &rule.name.0,
                        &seen,
                        &["quantity", "record", "consequences"],
                        errors,
                    );
                }
            }
        }
    }
}

fn validate_typed_uid(
    path: &Path,
    declaration: &str,
    uid: &ast::Uid,
    prefix: &str,
    errors: &mut Vec<Diagnostic>,
) {
    if let Err(error) = typed_uid(&uid.0, prefix, declaration) {
        errors.push(Diagnostic {
            path: Some(path.to_path_buf()),
            message: error.message,
        });
    }
}

fn duplicate_field(
    path: &Path,
    declaration: &str,
    field: &'static str,
    seen: &mut HashSet<&'static str>,
    errors: &mut Vec<Diagnostic>,
) {
    if !seen.insert(field) {
        errors.push(Diagnostic {
            path: Some(path.to_path_buf()),
            message: format!("`{declaration}` declares `{field}` more than once"),
        });
    }
}

fn require_fields(
    path: &Path,
    declaration: &str,
    seen: &HashSet<&str>,
    required: &[&str],
    errors: &mut Vec<Diagnostic>,
) {
    for field in required {
        if !seen.contains(field) {
            errors.push(Diagnostic {
                path: Some(path.to_path_buf()),
                message: format!("`{declaration}` needs `{field}`"),
            });
        }
    }
}

fn validate_switch(path: &Path, declaration: &str, quantity: &str, errors: &mut Vec<Diagnostic>) {
    if quantity != "0" && quantity != "1" {
        errors.push(Diagnostic {
            path: Some(path.to_path_buf()),
            message: format!("`{declaration}` quantity is a switch and must be 0 or 1"),
        });
    }
}

fn quoted(value: &str) -> String {
    serde_json::to_string(value).expect("strings serialize")
}
fn body(value: &str) -> String {
    format!("\"\"\"{value}\"\"\"")
}
fn quantity(value: &ast::Quantity) -> String {
    format!(
        "{}{}",
        value.value.0,
        value
            .unit
            .as_ref()
            .map_or(String::new(), |unit| format!(" @{}", unit.name.0))
    )
}
fn reference(value: &ast::Reference) -> String {
    if value.is_uri() {
        quoted(value.value())
    } else {
        format!("@{}", value.value())
    }
}

fn record_boundary_line(line: &str) -> Option<(usize, &str)> {
    let value = line.strip_prefix("} ")?;
    let leading_quotes = value.bytes().take_while(|byte| *byte == b'"').count();
    let trailing_quotes = value.bytes().rev().take_while(|byte| *byte == b'"').count();
    if leading_quotes != trailing_quotes || value.len() < leading_quotes * 2 {
        return None;
    }
    let uid = &value[leading_quotes..value.len() - trailing_quotes];
    uid_shape(uid, "r").then_some((leading_quotes, uid))
}

#[derive(Clone, Copy)]
enum DescriptionBoundaries {
    Encode,
    Decode,
    Canonical,
}

fn rewrite_description_boundaries(value: &str, mode: DescriptionBoundaries) -> Cow<'_, str> {
    if (value.starts_with('`') || value.starts_with('~'))
        && (fenced_source(value, "lingua").is_ok() || fenced_source(value, COMMAND_BLOCK).is_ok())
    {
        return Cow::Borrowed(value);
    }
    let mut output = None::<String>;
    let mut copied = 0;
    let mut start = 0;
    for segment in value.split_inclusive('\n') {
        let line = segment.strip_suffix('\n').unwrap_or(segment);
        if let Some((quotes, uid)) = record_boundary_line(line) {
            let next = match mode {
                DescriptionBoundaries::Encode => quotes + 1,
                DescriptionBoundaries::Decode => quotes.saturating_sub(1),
                DescriptionBoundaries::Canonical => quotes.max(1),
            };
            if next != quotes {
                let output = output.get_or_insert_with(|| String::with_capacity(value.len()));
                output.push_str(&value[copied..start]);
                output.push_str("} ");
                output.extend(std::iter::repeat_n('"', next));
                output.push_str(uid);
                output.extend(std::iter::repeat_n('"', next));
                copied = start + line.len();
            }
        }
        start += segment.len();
    }
    if let Some(mut output) = output {
        output.push_str(&value[copied..]);
        Cow::Owned(output)
    } else {
        Cow::Borrowed(value)
    }
}

fn encode_description_boundaries(value: &str) -> String {
    rewrite_description_boundaries(value, DescriptionBoundaries::Encode).into_owned()
}

fn decode_description_boundaries(value: &str) -> String {
    rewrite_description_boundaries(value, DescriptionBoundaries::Decode).into_owned()
}

fn record_field(field: &ast::RecordField) -> String {
    use ast::RecordField::*;
    match field {
        Identity(value) => format!("is #{}", concept_term(&value.predicate.0)),
        Assertion(value) => match &value.tail {
            Some(ast::AssertionTail::Link(link)) => format!(
                "#{} {}{}",
                concept_term(&value.predicate.0),
                reference(&link.target),
                link.amount.as_ref().map_or(String::new(), |amount| {
                    format!(": {}", quantity(&amount.quantity))
                })
            ),
            Some(ast::AssertionTail::Amount(amount)) => {
                format!(
                    "#{}: {}",
                    concept_term(&value.predicate.0),
                    quantity(&amount.quantity)
                )
            }
            None => format!("#{}", concept_term(&value.predicate.0)),
        },
    }
}

fn concept_term(value: &str) -> String {
    if value.is_empty()
        || value
            .chars()
            .any(|ch| ch.is_whitespace() || "#@:,(){}\"^".contains(ch))
    {
        serde_json::to_string(value).expect("Concept term serialization")
    } else {
        value.into()
    }
}

fn format_record(output: &mut String, record: &ast::Record) {
    let subject = match &record.header.subject {
        ast::RecordSubject::Slugged(value) => {
            format!("@{}: {}", value.slug.0, quantity(&value.quantity))
        }
        ast::RecordSubject::Anonymous(value) => quantity(value),
    };
    let fields: Vec<String> = record
        .header
        .rest
        .iter()
        .map(|item| record_field(&item.field))
        .collect();
    let comments = record.header.rest.iter().any(|item| item.comment.is_some());
    let title = record.title.value();
    let opening_uid = record.opening.uid();
    let mut compact = format!("{title} ({subject}");
    for field in &fields {
        compact.push_str(", ");
        compact.push_str(field);
    }
    compact.push_str(") {");
    if let Some(uid) = opening_uid {
        write!(compact, " {uid}").expect("writing to a String cannot fail");
    }
    if !comments && compact.chars().count() <= 150 {
        output.push_str(&compact);
        output.push('\n');
    } else {
        writeln!(output, "{title} (").expect("writing to a String cannot fail");
        write!(output, "    {subject}").expect("writing to a String cannot fail");
        for (index, item) in record.header.rest.iter().enumerate() {
            output.push(',');
            if let Some(comment) = &item.comment {
                write!(output, " {}", comment.0).expect("writing to a String cannot fail");
            }
            output.push_str("\n    ");
            output.push_str(&fields[index]);
        }
        output.push_str("\n) {");
        if let Some(uid) = opening_uid {
            write!(output, " {uid}").expect("writing to a String cannot fail");
        }
        output.push('\n');
    }
    if let Some(description) = &record.description {
        let encoded =
            rewrite_description_boundaries(&description.0, DescriptionBoundaries::Canonical);
        output.push_str(encoded.trim_end_matches('\n'));
        if !description.0.is_empty() {
            output.push('\n');
        }
    }
    output.push('}');
    if let Some(uid) = record.closing.uid() {
        write!(output, " {uid}").expect("writing to a String cannot fail");
    }
    output.push('\n');
}

fn format_frequency(output: &mut String, frequency: &ast::Frequency) {
    use ast::FrequencyField::*;
    writeln!(output, "Frequency {} {{", frequency.opening.0)
        .expect("writing to a String cannot fail");
    for field in &frequency.fields {
        match field {
            Title(v) => writeln!(output, "    title {}", quoted(&v.value.0)),
            Quantity(v) => writeln!(output, "    quantity {}", v.value.0),
            Every(v) => writeln!(output, "    every {} {}", v.count.0, v.unit.0),
            Timezone(v) => writeln!(output, "    timezone {}", quoted(&v.value.0)),
            NextAt(v) => writeln!(output, "    next_at {}", v.value.0),
            Definition(v) => writeln!(output, "    definition {}", quoted(&v.value.0)),
        }
        .expect("writing to a String cannot fail");
    }
    output.push('}');
    if let Some(uid) = &frequency.uid {
        write!(output, " ^{}", uid.value()).expect("writing to a String cannot fail");
    }
    output.push('\n');
}

fn format_karma(output: &mut String, karma: &ast::Karma) {
    use ast::RuleField::*;
    writeln!(output, "Karma {} {{\n    Rules {{", karma.opening.0)
        .expect("writing to a String cannot fail");
    for rule in &karma.rules.rules {
        writeln!(output, "        Rule {} {{", rule.name.0)
            .expect("writing to a String cannot fail");
        for field in &rule.fields {
            match field {
                Quantity(v) => writeln!(output, "            quantity {}", v.value.0),
                Frequency(v) => writeln!(output, "            frequency {}", reference(&v.value)),
                Record(v) => writeln!(output, "            record {}", reference(&v.value)),
                Condition(v) => writeln!(output, "            condition {}", body(&v.value.0)),
                Gate(v) => writeln!(output, "            gate {}", v.value.0),
                Carry(v) => writeln!(output, "            carry {}", v.value.0),
                Consequences(v) => {
                    writeln!(output, "            consequences {}", body(&v.value.0))
                }
                Note(v) => writeln!(output, "            note {}", quoted(&v.value.0)),
                Cadence(v) => writeln!(output, "            cadence {}", quoted(&v.value.0)),
                AnchorAt(v) => writeln!(output, "            anchor_at {}", v.value.0),
            }
            .expect("writing to a String cannot fail");
        }
        output.push_str("        }");
        if let Some(uid) = &rule.uid {
            write!(output, " ^{}", uid.value()).expect("writing to a String cannot fail");
        }
        output.push('\n');
    }
    output.push_str("    }\n}\n");
}

pub fn hash(bytes: &[u8]) -> String {
    let mut output = String::with_capacity(64);
    for byte in Sha256::digest(bytes) {
        write!(output, "{byte:02x}").expect("writing to a String cannot fail");
    }
    output
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Commitment {
    pub version: u32,
    pub generation: u64,
    pub relative_path: PathBuf,
    pub disk_hash: String,
    pub projection_hash: String,
    pub declarations: BTreeMap<String, String>,
    pub baseline: Vec<u8>,
}

impl Commitment {
    pub fn encode(&self) -> Result<Vec<u8>, Diagnostic> {
        postcard::to_allocvec(self).map_err(|error| Diagnostic {
            path: None,
            message: error.to_string(),
        })
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, Diagnostic> {
        postcard::from_bytes(bytes).map_err(|error| Diagnostic {
            path: None,
            message: error.to_string(),
        })
    }
}

pub fn state_paths(sync_dir: &Path, relative_file: &Path) -> StatePaths {
    let key = hash(relative_file.as_os_str().as_encoded_bytes());
    let proc = sync_dir.join("state").join("proc");
    StatePaths {
        commitment: proc.join("commitment").join(format!("{key}.state")),
        pending: proc.join("pending").join(format!("{key}.state")),
        conflict: proc.join("conflicts").join(format!("{key}.state")),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatePaths {
    pub commitment: PathBuf,
    pub pending: PathBuf,
    pub conflict: PathBuf,
}

#[cfg(test)]
mod tests {
    use super::*;

    const SOURCE: &str = r#"Rent (@rent: 1, is #task) { r_00000000000000000000000001
Pay it.
} r_00000000000000000000000001
Frequency monthly {
 title "Monthly"
 quantity 1
 every 1 month
 timezone "America/Sao_Paulo"
 next_at 2026-09-01T09:00:00-03:00
} ^freq_00000000000000000000000002
Karma home {
 Rules {
  Rule pay-rent {
   quantity 1
   frequency @monthly
   record @rent
   consequences """[{"kind":"set-concept","concept":"paid"}]"""
  } ^rule_00000000000000000000000003
 }
}
"#;

    #[test]
    fn a_language_example_with_another_identity_needs_the_command_marker() {
        let lesson = "Example (@example: 1, is #report) {\n~~~lingua\nprint(42);\n~~~\n}\n";
        assert_eq!(command_in_file(&parse(lesson).unwrap()).unwrap(), None);
        let program = lesson.replace("~~~lingua", "~~~lingua-command");
        assert_eq!(
            command_in_file(&parse(&program).unwrap()).unwrap(),
            Some("print(42);\n")
        );
        let without_identity = program.replace(", is #report", "");
        assert_eq!(
            command_in_file(&parse(&without_identity).unwrap()).unwrap(),
            Some("print(42);\n")
        );
        let malformed = program.replace("~~~\n}", "~~~\nextra text\n}");
        assert!(command_in_file(&parse(&malformed).unwrap()).is_err());
    }

    #[test]
    fn exporting_a_command_preserves_the_final_line_exactly() {
        for source in ["print(1);", "print(1);\n", "print(1);\n\n", ""] {
            let body = command_body(source, &[]).unwrap();
            let file = format!("Script (@script: 0) {{\n{body}}}\n");
            let doc = parse(&file).unwrap();
            assert_eq!(command_in_file(&doc).unwrap(), Some(source));
        }
    }

    #[test]
    fn script_export_preserves_the_exact_identity_and_nested_source() {
        let uid = "r_00000000000000000000000001";
        let source = "Nested (@nested: 2) { r_00000000000000000000000002\nText.\n} r_00000000000000000000000002\nprint(head(@nested));\n";
        for identity in ["", ", is #report", ", is #command"] {
            let original = format!("Script (@script: 1{identity}) {{ {uid}\n}} {uid}\n");
            let mut row = project(&parse(&original).unwrap())
                .unwrap()
                .records
                .remove(0);
            row.body = command_body(source, &row.assertions).unwrap();
            let exported = render_record(&row).unwrap();
            let doc = parse(&exported).unwrap();
            assert_eq!(command_in_file(&doc).unwrap(), Some(source));
            let records = project(&doc).unwrap().records;
            assert_eq!(records, [row]);
            assert_eq!(records[0].command_source().unwrap(), Some(source));
        }
    }

    #[test]
    fn hashes_use_fixed_width_lowercase_sha256() {
        assert_eq!(
            hash(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn nested_schema_round_trips_canonically() {
        let canonical = canonicalize(SOURCE).expect("parses");
        assert_eq!(canonicalize(&canonical).expect("parses again"), canonical);
        assert!(canonical.contains("Karma home {\n    Rules {\n        Rule pay-rent"));
    }

    #[test]
    fn state_is_below_the_reserved_machine_tree() {
        let paths = state_paths(Path::new("/sync"), Path::new("rent.lingua"));
        assert!(paths.commitment.starts_with("/sync/state/proc/commitment"));
        assert!(paths.pending.starts_with("/sync/state/proc/pending"));
        assert!(paths.conflict.starts_with("/sync/state/proc/conflicts"));
    }

    #[test]
    fn missing_declaration_uids_are_minted_once_and_formatted() {
        let source = r#"A note (0) {
A note.
}
"#;
        let (first, minted) = ensure_uids(source).expect("mint uid");
        assert_eq!(minted.len(), 1);
        assert!(first.contains(&format!("{{ {}", minted[0].uid)));
        assert!(first.contains(&format!("}} {}", minted[0].uid)));
        let (second, minted_again) = ensure_uids(&first).expect("read durable uid");
        assert!(minted_again.is_empty());
        assert_eq!(second, first);
    }

    #[test]
    fn same_titled_slugless_records_receive_distinct_uids() {
        let source = "Note (0) {\nFirst.\n}\nNote (0) {\nSecond.\n}\n";
        let (_, minted) = ensure_uids(source).expect("mint identities");
        assert_eq!(minted.len(), 2);
        assert_ne!(minted[0].uid, minted[1].uid);
    }

    #[test]
    fn database_projection_can_rewrite_complete_runtime_declarations() {
        let source = set_frequency_runtime(
            SOURCE,
            "freq_00000000000000000000000002",
            "Every week",
            0,
            (1, "week"),
            "UTC",
            "2026-09-08T09:00:00Z",
        )
        .expect("rewrite frequency");
        let source = set_rule_runtime(
            &source,
            "rule_00000000000000000000000003",
            0,
            "weekly",
            "freq_00000000000000000000000002",
            "rent",
            "r_00000000000000000000000001",
            Some(("@rent", "nonzero", "value")),
            "[]",
            Some("disabled while testing"),
        )
        .expect("rewrite rule");
        let project = project(&parse(&source).expect("parse rewritten source"))
            .expect("project rewritten source");

        assert_eq!(project.frequencies[0].slug, "monthly");
        assert_eq!(project.frequencies[0].quantity, 0);
        assert_eq!(project.frequencies[0].every, (1, "week".to_string()));
        assert_eq!(project.rules[0].slug, "pay-rent");
        assert_eq!(project.rules[0].frequency_slug, "weekly");
        assert_eq!(project.rules[0].condition.as_deref(), Some("@rent"));
        assert_eq!(
            project.rules[0].note.as_deref(),
            Some("disabled while testing")
        );
    }

    #[test]
    fn slug_only_references_are_bound_after_lince_mints_declaration_uids() {
        let source = r#"Counter (@counter: 0) {
Counter.
}
Frequency fast {
    quantity 1
    every 5 seconds
    timezone "UTC"
    next_at 2026-09-01T09:00:00Z
}
Karma demo {
    Rules {
        Rule toggle {
            quantity 1
            frequency @fast
            record @counter
            consequences """[{"kind":"set-quantity"}]"""
        }
    }
}
"#;
        let (with_uids, minted) = ensure_uids(source).expect("mint declaration identities");
        let identities = minted
            .iter()
            .map(|identity| (identity.name.clone(), identity.uid.clone()))
            .collect();
        let bound = bind_reference_uids(&with_uids, &identities).expect("bind references");
        let mut projected = project(&parse(&bound).expect("parse bound source")).expect("project");
        resolve_project_references(&mut projected, &identities).expect("resolve projected ids");

        assert_eq!(minted.len(), 3);
        assert_eq!(
            projected.rules[0].frequency_uid.as_deref(),
            Some(projected.frequencies[0].uid.as_str())
        );
        assert_eq!(
            projected.rules[0].record_uid.as_deref(),
            Some(projected.records[0].uid.as_str())
        );
    }

    #[test]
    fn slugless_and_keyword_named_records_are_unambiguous() {
        let source = "Karma (0) {\nA Record named Karma.\n}\nRule (@rule-note: 0) {\nA Record named Rule.\n}\n";
        let (source, _) = ensure_uids(source).expect("mint identities");
        let project = project(&parse(&source).expect("parse")).expect("project");
        assert_eq!(project.records.len(), 2);
        assert_eq!(project.records[0].slug, None);
        assert_eq!(project.records[1].slug.as_deref(), Some("rule-note"));
        for title in ["definition", "cadence", "anchor_at"] {
            assert!(parse(&format!("{title} (0) {{\n}}\n")).is_ok());
        }
    }

    #[test]
    fn metadata_comments_survive_formatting() {
        let source = "Commented (@commented: 0, // why it exists\n#done) {\nText.\n}\n";
        let canonical = canonicalize(source).expect("parse");
        assert!(canonical.contains("// why it exists"));
        assert_eq!(canonicalize(&canonical).expect("reparse"), canonical);
    }

    #[test]
    fn metadata_comments_survive_runtime_writeback() {
        let source = "Commented (@commented: 0, // completion is independent\n#done) { r_00000000000000000000000001\nText.\n} r_00000000000000000000000001\n";
        let projected = project(&parse(source).expect("parse")).expect("project");
        let rewritten = set_record_runtime(
            source,
            "r_00000000000000000000000001",
            "Commented",
            "Text.",
            "1",
            &projected.records[0].assertions,
        )
        .expect("rewrite");
        assert!(rewritten.contains("// completion is independent"));
        assert!(rewritten.contains("@commented: 1"));
    }

    #[test]
    fn a_record_has_at_most_one_identity_assertion() {
        let source = "Ambiguous (@ambiguous: 0, is #task, is #chapter) { r_00000000000000000000000001\nText.\n} r_00000000000000000000000001\n";
        let error = project(&parse(source).expect("parse")).expect_err("reject identities");
        assert!(error.message.contains("more than one identity"));
    }

    #[test]
    fn record_uid_must_match_on_both_description_boundaries() {
        let source =
            "Mismatch (0) { r_00000000000000000000000001\nText.\n} r_00000000000000000000000002\n";
        let error = parse(source).expect_err("reject mismatched boundary");
        assert!(error.message.contains("opens with uid"));
    }

    #[test]
    fn boundary_shaped_description_lines_are_escaped_reversibly() {
        let uid = "r_00000000000000000000000001";
        let source =
            format!("Boundary (@boundary: 0) {{ {uid}\n}} \"{uid}\"\n}} \"\"{uid}\"\"\n}} {uid}\n");
        let document = parse(&source).expect("parse escaped boundaries");
        let projected = project(&document).expect("project logical description");
        assert_eq!(
            projected.records[0].body,
            format!("}} {uid}\n}} \"{uid}\"\n")
        );
        assert_eq!(format(&document), source);

        let rewritten = set_record_runtime(
            &source,
            uid,
            "Boundary",
            &format!("}} {uid}\n}} \"{uid}\""),
            "0",
            &[],
        )
        .expect("escape logical runtime body");
        assert!(rewritten.contains(&format!("}} \"{uid}\"\n}} \"\"{uid}\"\"")));
    }
}
