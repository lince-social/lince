//! `.kicad_dru` custom design rules, which live in their own file beside the
//! board rather than inside it.
//!
//! A rule's name and its constraint kinds are typed. A `condition` is written in
//! KiCad's expression language, which this codec does not interpret: it is kept
//! as text, round tripped exactly, and any edit that would change its meaning is
//! refused as a read-only boundary with its span. An unknown constraint kind is
//! preserved the same way. The file is optional; a project without one must round
//! trip with no file created.
use crate::Result;
use crate::kicad::sexpr::{Atom, Node, Source, Span, write};
use std::path::Path;

/// KiCad writes a `.kicad_dru` as a bare sequence of forms with no root list, so
/// the reader wraps it before parsing. The wrapper holds no newline, which keeps
/// every reported line number equal to the one in the file on disk, and spans are
/// shifted back by its length before they leave this module.
const WRAP_PREFIX: &[u8] = b"(kicad_dru ";

/// Maximum rules in one file.
pub const MAX_RULES: usize = 4096;
/// Maximum constraints on one rule.
pub const MAX_CONSTRAINTS: usize = 64;
/// Newest `.kicad_dru` version this codec writes.
pub const RULES_VERSION: u32 = 1;
/// The conventional file extension.
pub const RULES_EXTENSION: &str = "kicad_dru";

/// A constraint kind this codec recognises. Anything else is kept opaquely.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ConstraintKind {
    /// Copper-to-copper clearance.
    Clearance,
    /// Hole-to-hole clearance.
    HoleClearance,
    /// Edge-to-copper clearance.
    EdgeClearance,
    /// Track width.
    TrackWidth,
    /// Annular ring width.
    AnnularWidth,
    /// Via diameter.
    ViaDiameter,
    /// Drill hole size.
    HoleSize,
    /// Physical clearance between any items.
    PhysicalClearance,
    /// Silk-to-silk clearance.
    SilkClearance,
    /// Minimum resolved spoke count on a thermal relief.
    MinResolvedSpokes,
    /// Disallowed item kinds.
    Disallow,
    /// Length matching.
    Length,
    /// Differential pair gap.
    DiffPairGap,
    /// Differential pair uncoupled length.
    DiffPairUncoupled,
    /// Via count.
    ViaCount,
    /// Skew between matched items.
    Skew,
    /// Thermal relief gap.
    ThermalReliefGap,
    /// Thermal spoke width.
    ThermalSpokeWidth,
    /// Zone connection style.
    ZoneConnection,
    /// Assertion expression.
    Assertion,
}
impl ConstraintKind {
    /// The KiCad spelling.
    pub fn name(self) -> &'static str {
        match self {
            Self::Clearance => "clearance",
            Self::HoleClearance => "hole_clearance",
            Self::EdgeClearance => "edge_clearance",
            Self::TrackWidth => "track_width",
            Self::AnnularWidth => "annular_width",
            Self::ViaDiameter => "via_diameter",
            Self::HoleSize => "hole_size",
            Self::PhysicalClearance => "physical_clearance",
            Self::SilkClearance => "silk_clearance",
            Self::MinResolvedSpokes => "min_resolved_spokes",
            Self::Disallow => "disallow",
            Self::Length => "length",
            Self::DiffPairGap => "diff_pair_gap",
            Self::DiffPairUncoupled => "diff_pair_uncoupled",
            Self::ViaCount => "via_count",
            Self::Skew => "skew",
            Self::ThermalReliefGap => "thermal_relief_gap",
            Self::ThermalSpokeWidth => "thermal_spoke_width",
            Self::ZoneConnection => "zone_connection",
            Self::Assertion => "assertion",
        }
    }
    /// Read a KiCad spelling, or `None` for a kind this codec does not know.
    pub fn parse(text: &str) -> Option<Self> {
        let all = [
            Self::Clearance,
            Self::HoleClearance,
            Self::EdgeClearance,
            Self::TrackWidth,
            Self::AnnularWidth,
            Self::ViaDiameter,
            Self::HoleSize,
            Self::PhysicalClearance,
            Self::SilkClearance,
            Self::MinResolvedSpokes,
            Self::Disallow,
            Self::Length,
            Self::DiffPairGap,
            Self::DiffPairUncoupled,
            Self::ViaCount,
            Self::Skew,
            Self::ThermalReliefGap,
            Self::ThermalSpokeWidth,
            Self::ZoneConnection,
            Self::Assertion,
        ];
        all.into_iter().find(|kind| kind.name() == text)
    }
}

/// One constraint of a rule.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Constraint {
    /// Kind as written.
    pub spelling: String,
    /// The typed kind, when this codec knows it.
    pub kind: Option<ConstraintKind>,
    /// `(min ...)`, `(max ...)` and `(opt ...)` values as written, in file order.
    /// Values stay as text because a rule may use any unit suffix KiCad accepts.
    pub bounds: Vec<(String, String)>,
    /// The whole constraint written out, which is what makes an unknown kind
    /// survive untouched.
    pub literal: String,
    /// Pre-order index of the `(constraint ...)` node.
    pub node: usize,
}
impl Constraint {
    /// True when this codec does not interpret the kind.
    pub fn opaque(&self) -> bool {
        self.kind.is_none()
    }
}

/// One custom rule.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rule {
    /// Rule name.
    pub name: String,
    /// `(condition "...")` as written. Never parsed.
    pub condition: Option<String>,
    /// `(severity ...)` as written.
    pub severity: Option<String>,
    /// `(layer ...)` as written.
    pub layer: Option<String>,
    /// Constraints in file order.
    pub constraints: Vec<Constraint>,
    /// Pre-order index of the `(rule ...)` node.
    pub node: usize,
}
impl Rule {
    /// True when any part of this rule is outside the typed model, so an edit to
    /// it must be refused.
    pub fn opaque(&self) -> bool {
        self.constraints.iter().any(Constraint::opaque)
    }
}

/// A rule as the Inspector lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RuleRef {
    /// Rule name.
    pub name: String,
    /// The condition text, unevaluated.
    pub condition: Option<String>,
    /// The constraint kinds, as written.
    pub constraints: Vec<String>,
    /// Byte span of the rule.
    pub at: Span,
    /// 1-based line of the rule.
    pub line: usize,
    /// True when some part of the rule is preserved but not interpreted.
    pub opaque: bool,
}

/// A parsed `.kicad_dru`.
#[derive(Clone, Debug)]
pub struct RulesFile {
    original: Vec<u8>,
    source: Source,
    version: u32,
    writable: bool,
    rules: Vec<Rule>,
}

impl RulesFile {
    /// Parse a custom rules file. Accepts the bare sequence of forms KiCad
    /// writes, a single rule, or nothing at all.
    pub fn parse(file: &str, bytes: &[u8]) -> Result<Self> {
        let mut wrapped = Vec::with_capacity(bytes.len() + WRAP_PREFIX.len() + 2);
        wrapped.extend_from_slice(WRAP_PREFIX);
        wrapped.extend_from_slice(bytes);
        wrapped.extend_from_slice(b")");
        let source = Source::parse(file, &wrapped)
            .map_err(|why| format!("{why} (reading {file} as a sequence of custom rule forms)"))?;
        let version = match source.child_named(0, "version") {
            Some(index) => source
                .node(index)
                .and_then(|n| n.text(1))
                .and_then(|t| t.parse::<u32>().ok())
                .ok_or_else(|| {
                    format!(
                        "{}: (version ...) is not an integer",
                        source.where_is(index)
                    )
                })?,
            None => RULES_VERSION,
        };
        let rule_nodes = source.children_named(0, "rule");
        if rule_nodes.len() > MAX_RULES {
            return Err(format!(
                "{file}: {} rules exceeds the {MAX_RULES} limit",
                rule_nodes.len()
            ));
        }
        let mut rules = Vec::new();
        for index in rule_nodes {
            rules.push(read_rule(&source, index)?);
        }
        let mut seen = std::collections::BTreeSet::new();
        for rule in &rules {
            if !seen.insert(rule.name.clone()) {
                return Err(format!(
                    "{}: duplicate rule name {:?}",
                    source.where_is(rule.node),
                    rule.name
                ));
            }
        }
        Ok(Self {
            original: bytes.to_vec(),
            writable: version <= RULES_VERSION,
            source,
            version,
            rules,
        })
    }

    /// The span a node occupies in the file on disk, with the reader's wrapper
    /// removed.
    pub fn span(&self, node: usize) -> Span {
        let raw = self.source.span(node).unwrap_or(Span {
            start: WRAP_PREFIX.len(),
            end: WRAP_PREFIX.len() + self.original.len(),
        });
        Span {
            start: raw.start.saturating_sub(WRAP_PREFIX.len()),
            end: raw.end.saturating_sub(WRAP_PREFIX.len()),
        }
    }

    /// The span of the whole file.
    pub fn whole(&self) -> Span {
        Span {
            start: 0,
            end: self.original.len(),
        }
    }

    /// The parsed source.
    pub fn source(&self) -> &Source {
        &self.source
    }
    /// The bytes to save: exactly the bytes opened, so a no-op save of a project
    /// that has a `.kicad_dru` is byte identical and a project without one
    /// creates no file.
    pub fn bytes(&self) -> &[u8] {
        &self.original
    }
    /// Declared version.
    pub fn version(&self) -> u32 {
        self.version
    }
    /// False when the file declares a version newer than this codec.
    pub fn writable(&self) -> bool {
        self.writable
    }
    /// Typed rules.
    pub fn parsed(&self) -> &[Rule] {
        &self.rules
    }

    /// The rules this file applies, as the Inspector lists them.
    pub fn rules(&self) -> Vec<RuleRef> {
        self.rules
            .iter()
            .map(|rule| {
                let at = self.span(rule.node);
                RuleRef {
                    name: rule.name.clone(),
                    condition: rule.condition.clone(),
                    constraints: rule
                        .constraints
                        .iter()
                        .map(|c| c.spelling.clone())
                        .collect(),
                    line: self.source.line_of(at.start + WRAP_PREFIX.len()),
                    at,
                    opaque: rule.opaque(),
                }
            })
            .collect()
    }

    /// One rule by name.
    pub fn rule(&self, name: &str) -> Option<&Rule> {
        self.rules.iter().find(|r| r.name == name)
    }

    /// Whether this codec may write a change to one rule, or why not. A rule with
    /// a condition or an unknown constraint kind is read-only, because changing it
    /// could change what the rule means.
    pub fn supported(&self, name: &str) -> crate::kicad::edit::Support {
        let whole = self.whole();
        if !self.writable {
            return crate::kicad::edit::Support::ReadOnly {
                reason: format!(
                    "{}: rules version {} is newer than this codec; the file stays read-only",
                    self.source.file(),
                    self.version
                ),
                at: whole,
            };
        }
        let Some(rule) = self.rule(name) else {
            return crate::kicad::edit::Support::ReadOnly {
                reason: format!("{}: no rule {name:?}", self.source.file()),
                at: whole,
            };
        };
        if let Some(condition) = &rule.condition
            && let Some(node) = self.source.child_named(rule.node, "condition")
        {
            return crate::kicad::edit::Support::ReadOnly {
                reason: format!(
                    "{}:{}: rule {name:?} is selected by the expression {condition:?}, which this codec keeps as text and never interprets; editing the rule could change which items it covers",
                    self.source.file(),
                    self.source
                        .line_of(self.source.span(node).map_or(0, |s| s.start))
                ),
                at: self.span(node),
            };
        }
        for constraint in &rule.constraints {
            if constraint.opaque() {
                return crate::kicad::edit::Support::ReadOnly {
                    reason: format!(
                        "{}:{}: rule {name:?} carries constraint kind {:?}, which this codec preserves but does not interpret",
                        self.source.file(),
                        self.source
                            .line_of(self.source.span(constraint.node).map_or(0, |s| s.start)),
                        constraint.spelling
                    ),
                    at: self.span(constraint.node),
                };
            }
        }
        crate::kicad::edit::Support::Writable
    }
}

/// Whether a project directory holds a custom rules file. Its absence is normal.
pub fn present(project_dir: &str) -> bool {
    let Ok(entries) = std::fs::read_dir(Path::new(project_dir)) else {
        return false;
    };
    entries.flatten().any(|entry| {
        entry
            .path()
            .extension()
            .is_some_and(|ext| ext == RULES_EXTENSION)
    })
}

/// The `.kicad_dru` file name a project of this name would use.
pub fn file_name(project: &str) -> String {
    format!("{project}.{RULES_EXTENSION}")
}

fn read_rule(source: &Source, index: usize) -> Result<Rule> {
    let at = source.where_is(index);
    let node = source
        .node(index)
        .ok_or_else(|| format!("{}: lost rule {index}", source.file()))?;
    let name = node
        .text(1)
        .ok_or_else(|| format!("{at}: rule has no name"))?
        .to_string();
    if name.trim().is_empty() {
        return Err(format!("{at}: rule name is empty"));
    }
    let text = |head: &str| node.child(head).and_then(|n| n.text(1)).map(str::to_string);
    let constraint_nodes = source.children_named(index, "constraint");
    if constraint_nodes.len() > MAX_CONSTRAINTS {
        return Err(format!(
            "{at}: rule {name:?} has {} constraints, above the {MAX_CONSTRAINTS} limit",
            constraint_nodes.len()
        ));
    }
    let mut constraints = Vec::new();
    for child in constraint_nodes {
        let cnode = source
            .node(child)
            .ok_or_else(|| format!("{at}: lost constraint"))?;
        let spelling = cnode
            .text(1)
            .ok_or_else(|| format!("{}: constraint has no kind", source.where_is(child)))?
            .to_string();
        let mut bounds = Vec::new();
        for bound in ["min", "max", "opt"] {
            if let Some(found) = cnode.child(bound)
                && let Some(value) = found.text(1)
            {
                bounds.push((bound.to_string(), value.to_string()));
            }
        }
        constraints.push(Constraint {
            kind: ConstraintKind::parse(&spelling),
            spelling,
            bounds,
            literal: write(cnode),
            node: child,
        });
    }
    if constraints.is_empty() {
        return Err(format!("{at}: rule {name:?} declares no constraint"));
    }
    Ok(Rule {
        name,
        condition: text("condition"),
        severity: text("severity"),
        layer: text("layer"),
        constraints,
        node: index,
    })
}

/// Serialize a rule as KiCad writes it, one constraint per line.
pub fn write_rule(rule: &Rule) -> String {
    let quoted = |text: &str| write(&Node::Atom(Atom::string(text)));
    let mut out = format!("(rule {}\n", quoted(&rule.name));
    if let Some(condition) = &rule.condition {
        out.push_str(&format!("\t(condition {})\n", quoted(condition)));
    }
    if let Some(layer) = &rule.layer {
        out.push_str(&format!("\t(layer {})\n", quoted(layer)));
    }
    if let Some(severity) = &rule.severity {
        out.push_str(&format!("\t(severity {severity})\n"));
    }
    for constraint in &rule.constraints {
        out.push_str(&format!("\t{}\n", constraint.literal));
    }
    out.push_str(")\n");
    out
}

/// A `(rule ...)` node built from typed parts, for authoring a new rule.
pub fn rule_node(name: &str, constraints: &[Node]) -> Node {
    let mut items = vec![Node::Atom(Atom::string(name))];
    items.extend(constraints.iter().cloned());
    Node::list("rule", items)
}
