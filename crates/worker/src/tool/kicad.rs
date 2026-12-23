//! The reviewed `kicad-cli` invocations (Ailuros 10 Schematics, 11 Boards, 19 Manufacturing),
//! and the bounded readers for what they produce.
//!
//! Four capabilities, each with the exact argument list its Record gives:
//!
//! | Capability | Arguments |
//! | --- | --- |
//! | `kicad.sch.erc` | `sch erc --format json --severity-all -o erc.json --exit-code-violations <sheet>` |
//! | `kicad.sch.netlist` | `sch export netlist --format kicadxml -o <netlist> <sheet>` |
//! | `kicad.pcb.drc` | `pcb drc --schematic-parity --refill-zones --exit-code-violations <board>` |
//! | `kicad.pcb.ipc2581` | `pcb export ipc2581 --version C --units mm -o <delivery> <board>` |
//!
//! **Parity needs the sheet.** `--schematic-parity` compares the board against the schematic, so
//! [`DRC`] declares `board`, `sheet` and `project` as input handles even though only `board`
//! appears in `argv`. A parity check dispatched without the sheet would pass without comparing
//! anything, so [`crate::closure::admit`] refuses that dispatch and names the missing member.
//!
//! **A violation is a finding, not a breakage.** `--exit-code-violations` makes a non-zero exit
//! the expected signal, so [`ERC`] and [`DRC`] set [`Adapter::exit_code_violations`]; see the
//! [module header](crate::tool) for how a non-zero exit is read.
//!
//! **The readers are bounded, over `quick-xml`.** Namespaces, attributes and entities are not
//! simple to read by hand, so the scanning is `quick-xml`'s and the policy is this module's: the
//! scanner refuses a document type declaration, a `CDATA` section, excessive depth and an
//! oversized document before it looks at any content, and it never expands an external entity,
//! because `quick-xml` resolves no entity the XML specification does not predefine. Those are the
//! shapes that turn an XML reader into an attack surface. A well-formed `&amp;` in a net name now
//! reads as the `&` it stands for; an entity nothing defines is refused by name rather than
//! expanded to nothing.
//!
//! **The field-level readback is not here.** [`read_ipc2581_root`] checks only that a delivery is
//! a well-formed, correctly namespaced revision C document inside these limits. Comparing its
//! layers, nets, pads and drill data against the design is
//! `lince_ecad::fabrication_review::readback_ipc2581`'s work, in the crate that owns the board
//! model; this crate depends on no other `lince-*` crate and must not start.

use std::collections::{BTreeMap, BTreeSet};

use quick_xml::errors::{Error as XmlError, IllFormedError};
use quick_xml::escape::{EscapeError, resolve_predefined_entity};
use quick_xml::events::{BytesRef, BytesStart, Event as XmlEvent};
use quick_xml::{Reader as XmlReader, XmlVersion};

use crate::limits::{Limits, Requirement};
use crate::tool::{Adapter, Arg, Redistribute, Rights, STDERR, STDOUT, supported, text};

/// What `kicad-cli` opens besides its inputs and the dynamic loader
/// ([`LOADER`](crate::tool::LOADER)): its own share tree, the system library tables, and the fonts
/// and schemas its graphics stack reads even with no display. Read **and execute**, and nothing
/// else is reachable; a path this host does not have is simply not granted. Under-declaring here
/// shows up as `kicad-cli` failing to start, which is the safe direction.
const RUNTIME: &[&str] = &[
    "/usr/share/kicad",
    "/etc/kicad",
    "/usr/share/fonts",
    "/etc/fonts",
    "/usr/share/glib-2.0/schemas",
    "/usr/share/mime",
];

/// KiCad's own terms. Running it imposes nothing on an original board design: the output of a
/// GPL tool is the designer's. Bundling it, or taking its code, are separate decisions, and the
/// official library exception is separate again.
const RIGHTS: Rights = Rights {
    licence: "GPL-3.0-or-later",
    redistribute: Redistribute::NotBundled,
    notes: "running kicad-cli imposes no licence on an original board design merely by \
            generating output; redistributing the tool or integrating its code are separate \
            decisions; the official library exception covers designs and generated files, while \
            redistributing the library or a subset as a collection stays under CC-BY-SA 4.0; \
            local footprint collections, symbols and third-party 3D assets need individual review",
};

/// KiCad 10 also loads the board engine when opening a schematic project,
/// and the schematic engine when checking board parity. Grant these exact
/// sibling modules and their dependencies, never the installation directory.
pub fn engines(adapter: &Adapter) -> &'static [&'static str] {
    match adapter.id {
        "kicad.sch.netlist" | "kicad.sch.erc" => &["_eeschema.kiface", "_pcbnew.kiface"],
        "kicad.pcb.drc" => &["_pcbnew.kiface", "_eeschema.kiface"],
        "kicad.pcb.ipc2581" => &["_pcbnew.kiface"],
        _ => &[],
    }
}

/// The primary engine of this invocation.
pub fn engine(adapter: &Adapter) -> Option<&'static str> {
    engines(adapter).first().copied()
}

/// The versions this adapter was reviewed against. KiCad 10.0 is the project source format the
/// trail selected.
const REVIEWED: &[&str] = &["10.0", "10.0.0", "10.0.1", "10.0.3"];

/// What a reader may take in. A document past any of these is refused unread.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReadLimits {
    pub max_bytes: usize,
    pub max_depth: usize,
    pub max_nets: usize,
    pub max_nodes: usize,
}

impl ReadLimits {
    pub const DEFAULT: ReadLimits = ReadLimits {
        max_bytes: 8 * 1024 * 1024,
        max_depth: 16,
        max_nets: 4096,
        max_nodes: 65536,
    };
}

impl Default for ReadLimits {
    fn default() -> ReadLimits {
        ReadLimits::DEFAULT
    }
}

mod erc;
pub use erc::read_erc;

/// Request a separate, bounded electrical report, including every severity.
pub const ERC: Adapter = Adapter {
    id: "kicad.sch.erc",
    program: "kicad-cli",
    reviewed: REVIEWED,
    arguments: &[
        Arg::Word("sch"),
        Arg::Word("erc"),
        Arg::Word("--format"),
        Arg::Word("json"),
        Arg::Word("--severity-all"),
        Arg::Word("-o"),
        Arg::Output("erc.json"),
        Arg::Word("--exit-code-violations"),
        Arg::Input("sheet"),
    ],
    inputs: &["sheet", "project"],
    needs: &[
        "the project's own symbol and footprint library tables",
        "the selected symbol libraries",
        "the project's electrical rule severities",
    ],
    runtime: RUNTIME,
    stdout: STDOUT,
    stderr: STDERR,
    from_stdout: None,
    unsupported: supported,
    outputs: &["erc.json"],
    max_output_bytes: 8 * 1024 * 1024,
    validate: erc::validate,
    diagnose: erc::diagnose,
    exit_code_violations: true,
    limits: Limits::CAD_KERNEL,
    requirement: Requirement::Confined,
    rights: RIGHTS,
    note: "electrical findings are read from the declared JSON report",
};

/// `kicad-cli sch export netlist --format kicadxml -o <netlist> <sheet>`.
pub const NETLIST: Adapter = Adapter {
    id: "kicad.sch.netlist",
    program: "kicad-cli",
    reviewed: REVIEWED,
    arguments: &[
        Arg::Word("sch"),
        Arg::Word("export"),
        Arg::Word("netlist"),
        Arg::Word("--format"),
        Arg::Word("kicadxml"),
        Arg::Word("-o"),
        Arg::Output("netlist.xml"),
        Arg::Input("sheet"),
    ],
    inputs: &["sheet", "project"],
    needs: &[
        "the project's own symbol and footprint library tables",
        "the selected symbol libraries",
    ],
    runtime: RUNTIME,
    stdout: STDOUT,
    stderr: STDERR,
    from_stdout: None,
    unsupported: supported,
    outputs: &["netlist.xml"],
    max_output_bytes: 8 * 1024 * 1024,
    validate: validate_netlist,
    diagnose: diagnose_netlist,
    exit_code_violations: false,
    limits: Limits::CAD_KERNEL,
    requirement: Requirement::Confined,
    rights: RIGHTS,
    note: "",
};

/// `kicad-cli pcb drc --schematic-parity --refill-zones --exit-code-violations <board>`.
///
/// The declared `drc.rpt` **is** the text report `kicad-cli` writes to standard output. The shim
/// captures that stream to a file in the tool's own working directory, the launcher reads it back
/// bounded by [`MAX_CAPTURE`](crate::launcher::MAX_CAPTURE), and
/// [`interpret`](crate::tool::interpret) writes it under this name
/// ([`Adapter::from_stdout`](crate::tool::Adapter::from_stdout)) before validating it. So the
/// verdict genuinely arrives now, and three things stay true:
///
/// - a capture past the cap is **reported as truncated**, never silently cut, and a truncated
///   capture is refused as a report rather than parsed: [`read_drc`] would otherwise read a cut
///   report with no trailer, and a report with no trailer must never read as a clean board;
/// - without a readable report a non-zero exit stays a failure, and nothing is adopted;
/// - with one, the violations travel as diagnostics and the report itself is adopted by hash.
pub const DRC: Adapter = Adapter {
    id: "kicad.pcb.drc",
    program: "kicad-cli",
    reviewed: REVIEWED,
    arguments: &[
        Arg::Word("pcb"),
        Arg::Word("drc"),
        Arg::Word("--schematic-parity"),
        Arg::Word("--refill-zones"),
        Arg::Word("--exit-code-violations"),
        Arg::Input("board"),
    ],
    inputs: &["board", "sheet", "project"],
    needs: &[
        "the project's own design rules and netclasses",
        "the project's footprint library tables",
        "the selected footprint libraries",
    ],
    runtime: RUNTIME,
    stdout: STDOUT,
    stderr: STDERR,
    // The report is the captured standard output, not a file the tool wrote.
    from_stdout: Some("drc.rpt"),
    unsupported: supported,
    outputs: &["drc.rpt"],
    max_output_bytes: 8 * 1024 * 1024,
    validate: validate_drc,
    diagnose: diagnose_drc,
    exit_code_violations: true,
    limits: Limits::CAD_KERNEL,
    requirement: Requirement::Confined,
    rights: RIGHTS,
    note: "its report is the captured standard output; a truncated capture is refused as a report \
           rather than read as a clean board",
};

/// `kicad-cli pcb export ipc2581 --version C --units mm -o <delivery> <board>`.
///
/// `--version` and `--units` are closed sets, not fixed words: a shop profile selects them, and a
/// closed set is how a selection travels without a caller string reaching `argv`.
pub const IPC2581: Adapter = Adapter {
    id: "kicad.pcb.ipc2581",
    program: "kicad-cli",
    reviewed: REVIEWED,
    arguments: &[
        Arg::Word("pcb"),
        Arg::Word("export"),
        Arg::Word("ipc2581"),
        Arg::Word("--version"),
        Arg::Choice {
            name: "version",
            allowed: &["C"],
        },
        Arg::Word("--units"),
        Arg::Choice {
            name: "units",
            allowed: &["mm", "in"],
        },
        Arg::Word("-o"),
        Arg::Output("delivery.xml"),
        Arg::Input("board"),
    ],
    inputs: &["board", "project"],
    needs: &[
        "the project's footprint library tables",
        "the selected footprint libraries",
        "the board stackup and the shop's accepted drill and test dialects",
    ],
    runtime: RUNTIME,
    stdout: STDOUT,
    stderr: STDERR,
    from_stdout: None,
    unsupported: supported,
    outputs: &["delivery.xml"],
    max_output_bytes: 64 * 1024 * 1024,
    validate: validate_ipc2581,
    diagnose: diagnose_ipc2581,
    exit_code_violations: false,
    limits: Limits::CAD_KERNEL,
    requirement: Requirement::Confined,
    rights: RIGHTS,
    note: "the field-level readback against the design is lince_ecad's work, not this adapter's",
};

/// The namespace an IPC-2581 document must declare.
pub const IPC2581_NAMESPACE: &str = "http://webstds.ipc.org/2581";

/// A delivery is a whole board's fabrication data, so it is read under the adapter's own output
/// ceiling rather than the readers' default.
pub const DELIVERY_LIMITS: ReadLimits = ReadLimits {
    max_bytes: 64 * 1024 * 1024,
    max_depth: 64,
    max_nets: 65536,
    max_nodes: 1 << 20,
};

fn validate_netlist(name: &str, bytes: &[u8]) -> Result<(), String> {
    text(name, bytes)?;
    let netlist = read_kicadxml(bytes, ReadLimits::DEFAULT)?;
    if netlist.nets.is_empty() {
        return Err("the netlist names no net".into());
    }
    Ok(())
}

fn diagnose_netlist(_name: &str, bytes: &[u8]) -> Vec<String> {
    match read_kicadxml(bytes, ReadLimits::DEFAULT) {
        Ok(netlist) => netlist
            .nets
            .iter()
            .map(|(net, members)| {
                let terminals: Vec<String> = members
                    .iter()
                    .map(|(reference, pin)| format!("{reference}.{pin}"))
                    .collect();
                format!("net {net}: {}", terminals.join(", "))
            })
            .collect(),
        Err(why) => vec![format!("the netlist could not be read: {why}")],
    }
}

fn validate_drc(name: &str, bytes: &[u8]) -> Result<(), String> {
    text(name, bytes)?;
    read_drc(bytes, ReadLimits::DEFAULT).map(|_| ())
}

fn diagnose_drc(_name: &str, bytes: &[u8]) -> Vec<String> {
    match read_drc(bytes, ReadLimits::DEFAULT) {
        Ok(report) => {
            let mut lines: Vec<String> = report
                .found
                .iter()
                .map(|(what, count)| format!("found {count} {what}"))
                .collect();
            lines.extend(report.violations);
            lines
        }
        Err(why) => vec![format!("the DRC report could not be read: {why}")],
    }
}

fn validate_ipc2581(name: &str, bytes: &[u8]) -> Result<(), String> {
    let root = read_ipc2581_root(bytes, DELIVERY_LIMITS)
        .map_err(|why| format!("Unexpected IPC format in {name}: {why}"))?;
    if root.namespace != IPC2581_NAMESPACE {
        return Err(format!(
            "Unexpected IPC format in {name}: the root namespace is {:?}, not {IPC2581_NAMESPACE:?}",
            root.namespace
        ));
    }
    if root.local != "IPC-2581" {
        return Err(format!(
            "Unexpected IPC format in {name}: the root element is {:?}, not \"IPC-2581\"",
            root.local
        ));
    }
    if root.revision.as_deref() != Some("C") {
        return Err(format!(
            "Unexpected IPC format in {name}: the revision is {:?}, not \"C\"",
            root.revision
        ));
    }
    Ok(())
}

fn diagnose_ipc2581(_name: &str, bytes: &[u8]) -> Vec<String> {
    match read_ipc2581_root(bytes, DELIVERY_LIMITS) {
        Ok(root) => vec![format!(
            "IPC-2581 revision {} in {}",
            root.revision.as_deref().unwrap_or("(none)"),
            root.namespace
        )],
        Err(why) => vec![format!("the delivery could not be read: {why}")],
    }
}

/// The connected groups a `kicadxml` netlist names, keyed by net name, each member a
/// `(reference, pin)` pair.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Netlist {
    pub nets: BTreeMap<String, BTreeSet<(String, String)>>,
}

impl Netlist {
    /// Every component terminal in every net.
    pub fn terminals(&self) -> usize {
        self.nets.values().map(BTreeSet::len).sum()
    }

    pub fn names(&self) -> Vec<&str> {
        self.nets.keys().map(String::as_str).collect()
    }
}

/// What a `pcb drc` text report says.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DrcReport {
    /// One line per violation, as the report wrote it.
    pub violations: Vec<String>,
    /// The report's own `** Found N … **` counts, by what was counted.
    pub found: BTreeMap<String, usize>,
}

impl DrcReport {
    /// Whether the report found nothing at all.
    pub fn clean(&self) -> bool {
        self.violations.is_empty() && self.found.values().all(|count| *count == 0)
    }
}

/// The root element of an XML document, as far as this crate reads one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Root {
    /// The element name without its prefix.
    pub local: String,
    /// The namespace the prefix (or the default `xmlns`) resolves to.
    pub namespace: String,
    /// Its `revision` attribute, when it carries one.
    pub revision: Option<String>,
}

/// Reads the three nets and seven terminals of a `kicadxml` netlist.
///
/// A bounded pull over `quick-xml`. It refuses, before any content:
///
/// - a document past `max_bytes`, or one that is not UTF-8;
/// - a document type declaration or a `CDATA` section (`<!…`);
/// - an entity reference (`&…;`) the XML specification does not predefine, in text or in an
///   attribute value, named in the refusal;
/// - a close tag that does not match the element it closes;
/// - nesting past `max_depth`;
/// - more than `max_nets` nets or `max_nodes` nodes.
///
/// Character references and the five predefined entities resolve, so an escaped net name reads.
///
/// It expects the `kicadxml` shape: a root `export`, nets inside `nets`, nodes inside a `net`.
pub fn read_kicadxml(bytes: &[u8], limits: ReadLimits) -> Result<Netlist, String> {
    let mut netlist = Netlist::default();
    let mut current: Option<String> = None;
    let mut nodes = 0usize;
    scan(bytes, limits, &mut |event: Event<'_>| match event {
        Event::Open {
            name,
            parent,
            attributes,
            depth,
        } => {
            if depth == 1 && name != "export" {
                return Err(format!("the root element is {name:?}, not \"export\""));
            }
            if name == "net" && parent == Some("nets") {
                let net = attribute(attributes, "name")
                    .ok_or_else(|| "a net without a name".to_string())?;
                if netlist.nets.len() >= limits.max_nets {
                    return Err(format!("more than {} nets", limits.max_nets));
                }
                netlist.nets.entry(net.clone()).or_default();
                current = Some(net);
            }
            if name == "node" && parent == Some("net") {
                let Some(net) = current.clone() else {
                    return Err("a node outside any net".into());
                };
                let reference = attribute(attributes, "ref")
                    .ok_or_else(|| format!("a node of net {net} without a reference"))?;
                let pin = attribute(attributes, "pin")
                    .ok_or_else(|| format!("a node of net {net} without a pin"))?;
                nodes += 1;
                if nodes > limits.max_nodes {
                    return Err(format!("more than {} nodes", limits.max_nodes));
                }
                netlist
                    .nets
                    .entry(net)
                    .or_default()
                    .insert((reference, pin));
            }
            Ok(())
        }
        Event::Close { name } => {
            if name == "net" {
                current = None;
            }
            Ok(())
        }
    })?;
    Ok(netlist)
}

/// Reads a `pcb drc` text report. Requires the report's own header and `** End of Report **`
/// trailer, so a truncated capture is a malformed output rather than a clean board.
pub fn read_drc(bytes: &[u8], limits: ReadLimits) -> Result<DrcReport, String> {
    if bytes.len() > limits.max_bytes {
        return Err(format!(
            "the report is {} bytes, past the {} byte limit",
            bytes.len(),
            limits.max_bytes
        ));
    }
    let body = std::str::from_utf8(bytes).map_err(|e| format!("the report is not UTF-8: {e}"))?;
    let first = body
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or_default();
    if !first.starts_with("** Drc report") {
        return Err(format!(
            "the first line is {first:?}, not a \"** Drc report\" header"
        ));
    }
    if !body.contains("** End of Report **") {
        return Err("the report has no \"** End of Report **\" trailer".into());
    }
    let mut report = DrcReport::default();
    for line in body.lines() {
        let line = line.trim();
        if let Some(rest) = line.strip_prefix("** Found ").and_then(|r| r.strip_suffix(" **")) {
            let (count, what) = rest.split_once(' ').unwrap_or((rest, "finding(s)"));
            if let Ok(count) = count.parse::<usize>() {
                report.found.insert(what.to_string(), count);
            }
            continue;
        }
        if line.starts_with('[') && line.contains("]:") {
            if report.violations.len() >= limits.max_nodes {
                return Err(format!("more than {} violations", limits.max_nodes));
            }
            report.violations.push(line.to_string());
        }
    }
    Ok(report)
}

/// Reads only the root element of an XML document: its local name, the namespace its prefix
/// resolves to and its `revision` attribute. Every refusal of [`read_kicadxml`] applies here too.
pub fn read_ipc2581_root(bytes: &[u8], limits: ReadLimits) -> Result<Root, String> {
    let mut root: Option<Root> = None;
    scan(bytes, limits, &mut |event: Event<'_>| {
        if let Event::Open {
            name,
            attributes,
            depth,
            ..
        } = event
            && depth == 1
        {
            let (prefix, local) = match name.split_once(':') {
                Some((prefix, local)) => (prefix, local),
                None => ("", name),
            };
            let declaration = if prefix.is_empty() {
                "xmlns".to_string()
            } else {
                format!("xmlns:{prefix}")
            };
            root = Some(Root {
                local: local.to_string(),
                namespace: attribute(attributes, &declaration).unwrap_or_default(),
                revision: attribute(attributes, "revision"),
            });
        }
        Ok(())
    })?;
    root.ok_or_else(|| "the document has no element".to_string())
}

/// The attributes of the element being opened, already unescaped.
type Attributes<'a> = &'a [(String, String)];

fn attribute(attributes: Attributes<'_>, name: &str) -> Option<String> {
    attributes
        .iter()
        .find(|(key, _)| key == name)
        .map(|(_, value)| value.clone())
}

/// What the scanner reports.
enum Event<'a> {
    Open {
        name: &'a str,
        parent: Option<&'a str>,
        attributes: Attributes<'a>,
        /// 1 for the root element.
        depth: usize,
    },
    Close {
        name: &'a str,
    },
}

/// The bounded scanner both readers share, driven by `quick-xml`. Every refusal happens before
/// `visit` sees the element that carries it, and a mismatched close is an error rather than
/// silence (`check_end_names`).
fn scan(
    bytes: &[u8],
    limits: ReadLimits,
    visit: &mut dyn FnMut(Event<'_>) -> Result<(), String>,
) -> Result<(), String> {
    if bytes.len() > limits.max_bytes {
        return Err(format!(
            "the document is {} bytes, past the {} byte limit",
            bytes.len(),
            limits.max_bytes
        ));
    }
    let body = std::str::from_utf8(bytes).map_err(|e| format!("the document is not UTF-8: {e}"))?;
    let mut reader = XmlReader::from_str(body);
    let config = reader.config_mut();
    config.check_end_names = true;
    config.allow_unmatched_ends = false;
    config.expand_empty_elements = false;
    config.allow_dangling_amp = false;

    let mut stack: Vec<String> = Vec::new();
    loop {
        let at = reader.buffer_position() as usize;
        match reader.read_event().map_err(|why| refusal(why, at))? {
            XmlEvent::Eof => break,
            // A document type declaration or a CDATA section never travels in a tool's output.
            XmlEvent::DocType(_) | XmlEvent::CData(_) => {
                return Err(format!(
                    "a declaration is refused at byte {at}: a document type declaration or CDATA \
                     section never travels in a tool's output"
                ));
            }
            // A reference in text: resolved when it is a character reference or one of the five
            // XML predefines, refused by name otherwise.
            XmlEvent::GeneralRef(reference) => {
                resolve(&reference, at)?;
            }
            XmlEvent::Start(start) => {
                let name = element(&start)?;
                let pairs = attributes_of(&start, at)?;
                if stack.len() + 1 > limits.max_depth {
                    return Err(format!(
                        "nesting past the depth limit of {} at byte {at}",
                        limits.max_depth
                    ));
                }
                visit(Event::Open {
                    name,
                    parent: stack.last().map(String::as_str),
                    attributes: &pairs,
                    depth: stack.len() + 1,
                })?;
                stack.push(name.to_owned());
            }
            XmlEvent::Empty(start) => {
                let name = element(&start)?;
                let pairs = attributes_of(&start, at)?;
                if stack.len() + 1 > limits.max_depth {
                    return Err(format!(
                        "nesting past the depth limit of {} at byte {at}",
                        limits.max_depth
                    ));
                }
                visit(Event::Open {
                    name,
                    parent: stack.last().map(String::as_str),
                    attributes: &pairs,
                    depth: stack.len() + 1,
                })?;
                visit(Event::Close { name })?;
            }
            XmlEvent::End(_) => {
                // `check_end_names` already proved this closes the element on top of the stack.
                let name = stack
                    .pop()
                    .ok_or_else(|| format!("the end tag at byte {at} closes nothing"))?;
                visit(Event::Close { name: &name })?;
            }
            XmlEvent::Text(_) | XmlEvent::Comment(_) | XmlEvent::Decl(_) | XmlEvent::PI(_) => (),
        }
    }
    if let Some(open) = stack.last() {
        return Err(format!("the element {open:?} was never closed"));
    }
    Ok(())
}

/// The element name exactly as written, prefix included: [`read_ipc2581_root`] needs the prefix to
/// find the `xmlns` declaration that binds it.
fn element<'s>(start: &'s BytesStart<'_>) -> Result<&'s str, String> {
    let name = start.name().0;
    if name.is_empty() {
        return Err("an element without a name".to_string());
    }
    Ok(name)
}

/// `name="value"` pairs, unescaped. A reference the five XML predefines do not define is refused
/// by name rather than expanded to nothing.
fn attributes_of(start: &BytesStart<'_>, at: usize) -> Result<Vec<(String, String)>, String> {
    let mut pairs = Vec::new();
    for attribute in start.attributes() {
        let attribute =
            attribute.map_err(|why| format!("a malformed attribute at byte {at}: {why}"))?;
        let key = attribute.key.as_ref().to_owned();
        let value = attribute
            .normalized_value(XmlVersion::Implicit1_0)
            .map_err(|why| refusal(why, at))?;
        pairs.push((key, value.into_owned()));
    }
    Ok(pairs)
}

/// One reference in text. A silently empty expansion would read as missing data, so an entity
/// nothing defines is an error that names it.
fn resolve(reference: &BytesRef<'_>, at: usize) -> Result<String, String> {
    if let Some(character) = reference
        .resolve_char_ref()
        .map_err(|why| refusal(why, at))?
    {
        return Ok(character.to_string());
    }
    let name: &str = reference;
    resolve_predefined_entity(name)
        .map(str::to_owned)
        .ok_or_else(|| format!("an unknown entity reference &{name}; is refused at byte {at}"))
}

/// A `quick-xml` failure in this reader's own words, keeping the wording each refusal already had.
fn refusal(error: XmlError, at: usize) -> String {
    match error {
        XmlError::Escape(EscapeError::UnrecognizedEntity(_, name)) => {
            format!("an unknown entity reference &{name}; is refused at byte {at}")
        }
        XmlError::Escape(other) => format!("an entity reference at byte {at} is refused: {other}"),
        XmlError::IllFormed(IllFormedError::MismatchedEndTag { expected, found }) => {
            format!("the end tag {found:?} at byte {at} does not close {expected:?}")
        }
        XmlError::IllFormed(IllFormedError::UnmatchedEndTag(name)) => {
            format!("the end tag {name:?} at byte {at} closes nothing")
        }
        XmlError::IllFormed(IllFormedError::UnclosedReference) => {
            format!("an unterminated entity reference at byte {at}")
        }
        other => format!("the document is malformed at byte {at}: {other}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_four_invocations_are_exactly_what_the_records_give() {
        let words = |adapter: &Adapter| -> Vec<&'static str> {
            adapter
                .arguments
                .iter()
                .map(|arg| match arg {
                    Arg::Word(word) => *word,
                    Arg::Input(_) => "<input>",
                    Arg::Output(_) => "<output>",
                    Arg::Choice { .. } => "<choice>",
                })
                .collect()
        };
        assert_eq!(
            words(&ERC),
            [
                "sch", "erc", "--format", "json", "--severity-all", "-o", "<output>",
                "--exit-code-violations", "<input>"
            ]
        );
        assert_eq!(
            words(&NETLIST),
            [
                "sch", "export", "netlist", "--format", "kicadxml", "-o", "<output>", "<input>"
            ]
        );
        assert_eq!(
            words(&DRC),
            [
                "pcb",
                "drc",
                "--schematic-parity",
                "--refill-zones",
                "--exit-code-violations",
                "<input>"
            ]
        );
        assert_eq!(
            words(&IPC2581),
            [
                "pcb", "export", "ipc2581", "--version", "<choice>", "--units", "<choice>", "-o",
                "<output>", "<input>"
            ]
        );
        // Parity compares the board with the sheet, so the sheet is a declared member.
        assert!(DRC.inputs.contains(&"sheet") && DRC.inputs.contains(&"project"));
        assert!(ERC.exit_code_violations && DRC.exit_code_violations);
        assert!(!NETLIST.exit_code_violations && !IPC2581.exit_code_violations);
    }
}
