//! **A schema 1 design becomes a KiCad project** (Ailuros 01, "Retain the schema 1 JSON reader in
//! `crates/ecad/src/lib.rs`. For B43, preview a conversion and verify six placements, twelve
//! terminals and five nets. Preserve each pin-to-pad mapping. Ask for review wherever the old
//! source lacks information, including real part values. Keep the original available. Reject a
//! conversion that silently fills gaps.").
//!
//! **Read by the retained reader.** The original is opened by `lince_ecad::Document::reopen`, the
//! schema 1 reader kept in `crates/ecad/src/lib.rs`, and only a file that declares schema 1 is
//! converted here.
//!
//! **Written as KiCad files, then read back.** [`preview`] writes the project (`<name>.kicad_pro`),
//! one root sheet, the project library (`Ailuros.kicad_sym` and `Ailuros.pretty/`) and both
//! library tables, all under `electronics/`. It reopens them with the same readers the rest of
//! Lince uses: `ProjectSheet::read` and `ProjectSheet::project`. Then it compares the reading
//! with the original: every placement by reference, every terminal by its pad, and every net by
//! its name and the `(reference, pad)` pairs it joins. Any difference refuses the conversion, so
//! a preview that returns is one whose counts ([`Conversion::placements`],
//! [`Conversion::terminals`], [`Conversion::nets`]) were read back, not assumed.
//!
//! **The pin-to-pad mapping is kept.** KiCad joins a symbol pin to the pad of the same number,
//! while a schema 1 terminal may name pin `1` and pad `11`. So each converted pin takes its pad's
//! number and the terminal's label as its name. Every terminal's old pin number is listed beside
//! its new one in [`Conversion::mappings`], and each model port keeps its terminal
//! ([`MODEL_PINS_PROPERTY`]).
//!
//! **Missing information is asked, never filled.** Schema 1 records no part value, so each
//! placement's value is a [`Question`]. Until every question has an answer, the preview still
//! shows the files, written with KiCad's empty value `~`, but [`Session::accept_schema1`] refuses
//! it, naming each question. Whatever the conversion draws itself is listed in
//! [`Conversion::drawn`]: symbol bodies, label stubs, and the KiCad pin types that stand in for
//! roles KiCad cannot state. Whatever it does not carry is listed in
//! [`Conversion::not_converted`]: the board outline, copper and poses, the old wire drawings and
//! module ports. Nothing is dropped without a line.
//!
//! **The original stays.** Accepting writes the original bytes, unchanged, to
//! `electronics/schema1/<name>.json` ([`ORIGINAL_DIR`]) in the same batch as the KiCad files. That
//! member is its own source family ([`FAMILY`]), read by the same retained reader.

use std::collections::{BTreeMap, BTreeSet};

use lince_ailuros_package::manifest::Role as MemberRole;
use lince_ecad::kicad::circuit::ProjectSheet;
use lince_ecad::kicad::component::MODEL_PINS_PROPERTY;
use lince_ecad::kicad::sexpr::{Atom, Node, write};
use lince_ecad::kicad::sheet::SheetFile;
use lince_ecad::kicad::{
    FOOTPRINT_VERSION, GENERATOR, Identities, LIB_TABLE_VERSION, SHEET_VERSION, SYMBOL_VERSION,
    nm_to_mm,
};
use lince_ecad::{Document, Id, Part, Point, Role, Side};

use crate::objects::{Discipline, ObjectKey, ObjectRef, Resolved};
use crate::session::{Preview, Session};
use crate::sources::{Family, SourceHandler, Support};
use crate::{Error, ProjectId};

/// Where an accepted conversion keeps its original, as `<name>.json`.
pub const ORIGINAL_DIR: &str = "electronics/schema1/";
/// The KiCad project's own library nickname, as the card and **New component** name it.
pub const LIBRARY: &str = "Ailuros";
/// The empty value KiCad writes, used in a preview for a value still unanswered.
pub const UNANSWERED: &str = "~";
/// The longest project name a conversion takes.
pub const MAX_NAME: usize = 64;

/// Where a converted project's KiCad files live.
const ELECTRONICS: &str = "electronics/";
/// The length of a label stub drawn from a pin's connection point, nm (2.54 mm).
const STUB: i64 = 2_540_000;
/// A pin's length, nm (2.54 mm).
const PIN_LENGTH: i64 = 2_540_000;

/// One terminal's mapping: the schema 1 pin, the pad it lands on, and the KiCad pin that now
/// stands for it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PinMap {
    /// The placement's reference, `J1`.
    pub reference: String,
    /// The terminal's label, which is the KiCad pin's name.
    pub label: String,
    /// The pin number schema 1 gave it.
    pub schema1_pin: String,
    /// The package pad it lands on, unchanged.
    pub pad: String,
    /// The KiCad pin number: the pad's, because KiCad joins a pin to the pad of its number.
    pub kicad_pin: String,
}

/// Information the original lacks, which a person must give before the conversion is accepted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Question {
    /// The placement it is about, which is also the key its answer is given under.
    pub reference: String,
    /// What is asked, in a builder's words.
    pub asks: String,
}

/// A previewed conversion: the files it would write and what was verified, asked, drawn and left
/// out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Conversion {
    /// The KiCad project name, the stem of every project file.
    pub name: String,
    /// The original bytes, kept unchanged.
    pub original: Vec<u8>,
    /// The answers this preview was written with, by reference.
    pub answers: BTreeMap<String, String>,
    /// Every member the acceptance writes, by package path, the original included.
    pub files: BTreeMap<String, Vec<u8>>,
    /// Placements read back from the written sheet.
    pub placements: usize,
    /// Terminals read back, each on the pad the original names.
    pub terminals: usize,
    /// Nets read back, each joining the pads the original joins under the same name.
    pub nets: usize,
    /// Every terminal's old pin number beside its KiCad pin.
    pub mappings: Vec<PinMap>,
    /// What the original lacks and nobody has answered yet. Acceptance waits for none.
    pub questions: Vec<Question>,
    /// What the conversion drew or chose itself, each stated.
    pub drawn: Vec<String>,
    /// What the original holds and the KiCad project does not carry, each stated. The original
    /// keeps all of it.
    pub not_converted: Vec<String>,
}

impl Session {
    /// Preview the conversion of the schema 1 design `original` into this project's KiCad project
    /// `name`, writing each answered value. Nothing is staged.
    ///
    /// Refused for an existing KiCad project or library beyond the untouched
    /// protoboard seed, when the original is not schema 1, or when the
    /// written project does not read back as the original.
    pub fn preview_schema1(
        &self,
        name: &str,
        original: &[u8],
        answers: &BTreeMap<String, String>,
    ) -> Result<Conversion, Error> {
        let taken: Vec<&String> = self
            .sources()
            .keys()
            .filter(|path| {
                path.strip_prefix(ELECTRONICS).is_some_and(|rest| {
                    rest.ends_with(".kicad_pro")
                        || rest.ends_with(".kicad_sch")
                        || rest == "sym-lib-table"
                        || rest == "fp-lib-table"
                        || rest.starts_with(&format!("{LIBRARY}."))
                        || rest.starts_with("schema1/")
                })
            })
            .collect();
        let blank = self.blank_bench_circuit();
        if let Some(first) = taken.first().filter(|_| blank.is_none()) {
            return Err(Error::Unsupported {
                what: "schema 1 conversion".to_owned(),
                reason: format!(
                    "this revision already carries {first}. A conversion needs a project without \
                     a KiCad circuit or the untouched circuit of a new protoboard."
                ),
            });
        }
        let mut converted = preview(name, original, answers).map_err(|reason| Error::Unsupported {
            what: "schema 1 conversion".to_owned(),
            reason,
        })?;
        if let Some([project, sheet]) = blank {
            converted.drawn.push(format!(
                "Accept replaces the empty protoboard project {project} and {sheet} and its blank library"
            ));
        }
        Ok(converted)
    }

    /// The edit that adopts `conversion`: one batch writing every KiCad file and the original.
    ///
    /// The conversion is previewed again from its original and answers, so files changed after
    /// the preview never reach the project. Refused while any question is unanswered, naming each.
    pub fn accept_schema1(&self, conversion: &Conversion) -> Result<Preview, Error> {
        let fresh =
            self.preview_schema1(&conversion.name, &conversion.original, &conversion.answers)?;
        if !fresh.questions.is_empty() {
            let asked: Vec<String> = fresh.questions.iter().map(|q| q.asks.clone()).collect();
            return Err(Error::Refused(format!(
                "the conversion of {} still asks: {}",
                fresh.name,
                asked.join("; ")
            )));
        }
        self.preview_conversion(fresh.files)
    }
}

/// The conversion of `original` into the KiCad project `name`, as [`Session::preview_schema1`]
/// states it, for any project that has no KiCad project yet.
pub fn preview(
    name: &str,
    original: &[u8],
    answers: &BTreeMap<String, String>,
) -> Result<Conversion, String> {
    if name.is_empty()
        || name.len() > MAX_NAME
        || !name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        return Err(format!(
            "{name:?} is not a project name: use 1 to {MAX_NAME} letters, digits, '_' or '-'"
        ));
    }
    #[derive(serde::Deserialize)]
    struct Declared {
        schema: u16,
    }
    let declared: Declared = serde_json::from_slice(original)
        .map_err(|e| format!("the original is not a design file: {e}"))?;
    if declared.schema != 1 {
        return Err(format!(
            "the original declares schema {}; this conversion reads schema 1",
            declared.schema
        ));
    }
    let doc = Document::reopen(original)?;
    let design = doc.design();
    if design.modules.len() != 1 || design.modules.values().any(|m| m.parent.is_some()) {
        return Err(format!(
            "the original has {} modules; a design of nested modules is not converted",
            design.modules.len()
        ));
    }
    let mut ids = Identities::seeded(&format!(
        "schema 1 conversion {name} {}",
        crate::session::sha256_hex(original)
    ));

    // The references, each answered or asked.
    let mut references = BTreeSet::new();
    for instance in design.instances.values() {
        plain("reference", &instance.label)?;
        if !references.insert(instance.label.clone()) {
            return Err(format!(
                "{} names two placements; references must be unique",
                instance.label
            ));
        }
    }
    if let Some(unknown) = answers.keys().find(|r| !references.contains(*r)) {
        return Err(format!(
            "an answer is given for {unknown}, which the original does not place"
        ));
    }
    let mut questions = Vec::new();
    let mut values = BTreeMap::new();
    for instance in design.instances.values() {
        let part = &design.parts[&instance.part];
        let value = match (answers.get(&instance.label), instance.properties.get("Value")) {
            (Some(answer), _) => {
                plain("value", answer)?;
                answer.clone()
            }
            (None, Some(stated)) => stated.clone(),
            (None, None) => {
                questions.push(Question {
                    reference: instance.label.clone(),
                    asks: format!(
                        "the real value of {} ({} in {} {}): the original records none",
                        instance.label, part.symbol, part.library, part.version
                    ),
                });
                UNANSWERED.to_owned()
            }
        };
        values.insert(instance.label.clone(), value);
    }

    // The library: one symbol and one footprint per part.
    let mut drawn = vec![
        "each symbol body is drawn as a rectangle beside its pins; the original has no body \
         drawing"
            .to_owned(),
        format!(
            "each net is drawn as a {} mm wire stub and a label at every pin it joins; the \
             original's wire drawings are not used",
            nm_to_mm(STUB)
        ),
    ];
    let mut symbols = String::new();
    let mut sheet_symbols = String::new();
    let mut footprints = BTreeMap::new();
    let mut names = BTreeSet::new();
    let mut mappings = Vec::new();
    let mut sides: BTreeMap<Id, BTreeMap<String, i64>> = BTreeMap::new();
    for (&id, part) in &design.parts {
        for (what, text) in [("symbol", &part.symbol), ("footprint", &part.footprint)] {
            if text.is_empty()
                || !text
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "_-.".contains(c))
            {
                return Err(format!(
                    "part {id} names {what} {text:?}, which is not a KiCad library name"
                ));
            }
            if !names.insert((what, text.clone())) {
                return Err(format!(
                    "two parts draw the {what} {text}; rename one in the original before \
                     converting it"
                ));
            }
        }
        let first = design
            .instances
            .values()
            .find(|i| i.part == id)
            .map(|i| i.label.clone());
        let prefix: String = first
            .as_deref()
            .unwrap_or("U")
            .chars()
            .take_while(|c| c.is_ascii_alphabetic())
            .collect();
        let (body, pins, kinds) = symbol_body(id, part, &mut sides)?;
        for note in kinds {
            if !drawn.contains(&note) {
                drawn.push(note);
            }
        }
        let definition = |name: &str| {
            symbol_definition(name, part, &prefix, &body, &pins)
        };
        symbols.push_str(&definition(&part.symbol));
        sheet_symbols.push_str(&definition(&format!("{LIBRARY}:{}", part.symbol)));
        footprints.insert(part.footprint.clone(), footprint(part)?);
        for instance in design.instances.values().filter(|i| i.part == id) {
            for t in part.terminals.values() {
                mappings.push(PinMap {
                    reference: instance.label.clone(),
                    label: t.label.clone(),
                    schema1_pin: t.pin.clone(),
                    pad: t.pad.clone(),
                    kicad_pin: t.pad.clone(),
                });
            }
        }
    }
    mappings.sort_by(|a, b| (&a.reference, &a.pad).cmp(&(&b.reference, &b.pad)));

    // The sheet, first with its placements alone so the codec states every pin's connection
    // point, then with the stubs and labels drawn to those points.
    let root = ids.next();
    let mut placed = String::new();
    for instance in design.instances.values() {
        if instance.symbol_rotation_mdeg != 0 {
            return Err(format!(
                "{} is turned on the sheet, which schema 1 does not state",
                instance.label
            ));
        }
        let part = &design.parts[&instance.part];
        let [x, y] = instance.schematic_at.map(nm_to_mm);
        let at = format!("(at {x} {y} 0)");
        let mut text = format!(
            "  (symbol (lib_id {}) {at} (unit 1)\n    (uuid {})\n",
            q(&format!("{LIBRARY}:{}", part.symbol)),
            q(&ids.next())
        );
        let footprint_id = format!("{LIBRARY}:{}", part.footprint);
        for (key, value, hidden) in [
            ("Reference", instance.label.as_str(), false),
            ("Value", values[&instance.label].as_str(), false),
            ("Footprint", footprint_id.as_str(), true),
        ] {
            text.push_str(&format!(
                "    (property {} {} {at}{})\n",
                q(key),
                q(value),
                if hidden { " (hide yes)" } else { "" }
            ));
        }
        for t in part.terminals.values() {
            text.push_str(&format!(
                "    (pin {} (uuid {}))\n",
                q(&t.pad),
                q(&ids.next())
            ));
        }
        text.push_str(&format!(
            "    (instances (project {} (path {} (reference {}) (unit 1)))))\n",
            q(name),
            q(&format!("/{root}")),
            q(&instance.label)
        ));
        placed.push_str(&text);
    }
    let sheet_name = format!("{name}.kicad_sch");
    let head = format!(
        "(kicad_sch (version {SHEET_VERSION}) (generator {})\n  (uuid {}) (paper \"A4\")\n  \
         (lib_symbols\n{sheet_symbols}  )\n",
        q(GENERATOR),
        q(&root)
    );
    let tail = "  (sheet_instances (path \"/\" (page \"1\"))))\n";
    let bare = format!("{head}{placed}{tail}");
    let parsed = SheetFile::parse(&sheet_name, bare.as_bytes())?;
    let mut anchors: BTreeMap<(String, String), Point> = BTreeMap::new();
    for symbol in parsed.symbols() {
        for (number, at, _) in parsed.pin_anchors(symbol)? {
            anchors.insert((symbol.reference.clone(), number), at);
        }
    }
    let mut connections = String::new();
    for net in design.nets.values() {
        plain("net name", &net.name)?;
        for pin in &net.pins {
            let instance = &design.instances[&pin.instance];
            let part = &design.parts[&instance.part];
            let t = &part.terminals[&pin.terminal];
            let at = *anchors
                .get(&(instance.label.clone(), t.pad.clone()))
                .ok_or_else(|| {
                    format!(
                        "{} pin {} has no connection point on the written sheet",
                        instance.label, t.pad
                    )
                })?;
            // A pin on the body's left points left, one on its right points right.
            let side = sides[&instance.part][&t.pad];
            let end = [at[0] + side * STUB, at[1]];
            // The imported document names nets at project scope. A local
            // label would re-export DRIVE as /DRIVE and change its identity.
            connections.push_str(&format!(
                "  (wire (pts (xy {} {}) (xy {} {})) (stroke (width 0) (type default)) \
                 (uuid {}))\n  (global_label {} (shape passive) (at {} {} {}) (effects (font (size 1.27 1.27)) \
                 (justify {})) (uuid {}))\n",
                nm_to_mm(at[0]),
                nm_to_mm(at[1]),
                nm_to_mm(end[0]),
                nm_to_mm(end[1]),
                q(&ids.next()),
                q(&net.name),
                nm_to_mm(end[0]),
                nm_to_mm(end[1]),
                if side < 0 { 0 } else { 180 },
                if side < 0 { "right" } else { "left" },
                q(&ids.next())
            ));
        }
    }
    let sheet = format!("{head}{placed}{connections}{tail}");

    // Every KiCad file, by its name inside the KiCad project.
    let mut kicad: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    kicad.insert(
        format!("{name}.kicad_pro"),
        format!("{{\"meta\":{{\"filename\":\"{name}.kicad_pro\",\"version\":1}}}}\n").into_bytes(),
    );
    kicad.insert(sheet_name.clone(), sheet.into_bytes());
    kicad.insert(
        format!("{LIBRARY}.kicad_sym"),
        format!(
            "(kicad_symbol_lib (version {SYMBOL_VERSION}) (generator {})\n{symbols})\n",
            q(GENERATOR)
        )
        .into_bytes(),
    );
    for (footprint_name, text) in footprints {
        kicad.insert(
            format!("{LIBRARY}.pretty/{footprint_name}.kicad_mod"),
            text.into_bytes(),
        );
    }
    for (table, kind, uri) in [
        ("sym-lib-table", "sym_lib_table", format!("{LIBRARY}.kicad_sym")),
        ("fp-lib-table", "fp_lib_table", format!("{LIBRARY}.pretty")),
    ] {
        kicad.insert(
            table.to_owned(),
            format!(
                "({kind} (version {LIB_TABLE_VERSION})\n  (lib (name {}) (type \"KiCad\") (uri \
                 {}) (options \"\") (descr \"\")))\n",
                q(LIBRARY),
                q(&format!("${{KIPRJMOD}}/{uri}"))
            )
            .into_bytes(),
        );
    }

    // Read back, and compared with the original.
    let read = ProjectSheet::read(&kicad)?;
    let projection = read.project(&kicad, doc.id())?;
    let back = projection.document.design();
    let (placements, terminals, nets) = compare(design, back)?;

    let mut not_converted = Vec::new();
    let board = &design.board;
    not_converted.push(format!(
        "the board: its {} × {} mm outline and {} copper item(s); add the board from the sheet \
         and route it again",
        nm_to_mm(board.max[0] - board.min[0]),
        nm_to_mm(board.max[1] - board.min[1]),
        board.copper.len()
    ));
    for instance in design.instances.values() {
        not_converted.push(format!(
            "the board pose of {}: at ({}, {}) mm, {} quarter turn(s){}",
            instance.label,
            nm_to_mm(instance.board_at[0]),
            nm_to_mm(instance.board_at[1]),
            instance.quarter_turns,
            if instance.mirrored { ", mirrored" } else { "" }
        ));
    }
    if !design.wires.is_empty() {
        not_converted.push(format!(
            "{} schematic wire drawing(s); the sheet draws its connections by label",
            design.wires.len()
        ));
    }
    for module in design.modules.values() {
        for (port, pin) in &module.ports {
            let instance = &design.instances[&pin.instance];
            let t = &design.parts[&instance.part].terminals[&pin.terminal];
            not_converted.push(format!(
                "module port {port} at {}.{}: a single sheet has no ports",
                instance.label, t.pad
            ));
        }
    }

    let mut files: BTreeMap<String, Vec<u8>> = kicad
        .into_iter()
        .map(|(file, bytes)| (format!("{ELECTRONICS}{file}"), bytes))
        .collect();
    files.insert(format!("{ORIGINAL_DIR}{name}.json"), original.to_vec());
    Ok(Conversion {
        name: name.to_owned(),
        original: original.to_vec(),
        answers: answers.clone(),
        files,
        placements,
        terminals,
        nets,
        mappings,
        questions,
        drawn,
        not_converted,
    })
}

/// The written project read back against the original: the same references, each terminal on
/// the pad and with the label the original gives it, and each net joining the same pads under
/// the same name. The counts of each, or the first difference.
fn compare(
    original: &lince_ecad::Design,
    back: &lince_ecad::Design,
) -> Result<(usize, usize, usize), String> {
    let by_reference = |design: &lince_ecad::Design| -> BTreeMap<String, Id> {
        design
            .instances
            .iter()
            .map(|(&id, i)| (i.label.clone(), id))
            .collect()
    };
    let ours = by_reference(original);
    let theirs = by_reference(back);
    if ours.keys().ne(theirs.keys()) {
        return Err(format!(
            "the written sheet places {:?}, the original {:?}",
            theirs.keys().collect::<Vec<_>>(),
            ours.keys().collect::<Vec<_>>()
        ));
    }
    // Each terminal by (reference, pad), with its label.
    let terminals = |design: &lince_ecad::Design| -> BTreeMap<(String, String), String> {
        design
            .instances
            .values()
            .flat_map(|i| {
                design.parts[&i.part]
                    .terminals
                    .values()
                    .map(move |t| ((i.label.clone(), t.pad.clone()), t.label.clone()))
            })
            .collect()
    };
    let ours_terminals = terminals(original);
    let theirs_terminals = terminals(back);
    if ours_terminals != theirs_terminals {
        let differs = ours_terminals
            .iter()
            .find(|(key, label)| theirs_terminals.get(*key) != Some(*label))
            .map(|((r, pad), _)| format!("{r} pad {pad}"))
            .unwrap_or_else(|| "a terminal the original does not have".to_owned());
        return Err(format!(
            "the written library does not land every pin on its pad: {differs}"
        ));
    }
    // Each net by name, as the (reference, pad) pairs it joins.
    let nets = |design: &lince_ecad::Design| -> BTreeMap<String, BTreeSet<(String, String)>> {
        let mut out: BTreeMap<String, BTreeSet<(String, String)>> = BTreeMap::new();
        for net in design.nets.values() {
            let pins = out.entry(net.name.clone()).or_default();
            for pin in &net.pins {
                let i = &design.instances[&pin.instance];
                let t = &design.parts[&i.part].terminals[&pin.terminal];
                pins.insert((i.label.clone(), t.pad.clone()));
            }
        }
        out
    };
    let ours_nets = nets(original);
    let theirs_nets = nets(back);
    if ours_nets != theirs_nets || back.nets.len() != original.nets.len() {
        let differs = ours_nets
            .iter()
            .find(|(name, pins)| theirs_nets.get(*name) != Some(*pins))
            .map(|(name, _)| name.clone())
            .unwrap_or_else(|| "a net the original does not have".to_owned());
        return Err(format!(
            "the written sheet does not join the original's nets: {differs} differs"
        ));
    }
    Ok((ours.len(), ours_terminals.len(), ours_nets.len()))
}

/// The pins of one part in library coordinates (y up), each terminal's pin at the place the
/// original draws it, numbered by its pad and named by its label; the body rectangle beside them;
/// and a line for each role the KiCad pin type cannot state exactly. Records in `sides` whether
/// each pin, by pad, sits on the body's left (`-1`) or right (`1`).
fn symbol_body(
    id: Id,
    part: &Part,
    sides: &mut BTreeMap<Id, BTreeMap<String, i64>>,
) -> Result<(String, String, Vec<String>), String> {
    let mut notes = Vec::new();
    let xs: Vec<i64> = part.terminals.values().map(|t| t.symbol_at[0]).collect();
    let ys: Vec<i64> = part.terminals.values().map(|t| -t.symbol_at[1]).collect();
    let (Some(&left), Some(&right)) = (xs.iter().min(), xs.iter().max()) else {
        return Err(format!("part {id} has no terminals"));
    };
    let (Some(&low), Some(&high)) = (ys.iter().min(), ys.iter().max()) else {
        return Err(format!("part {id} has no terminals"));
    };
    let two_sided = left != right;
    if two_sided && right - left < 3 * PIN_LENGTH {
        return Err(format!(
            "part {id} draws pins {} mm apart across its body; the conversion needs {} mm to \
             draw a body between them",
            nm_to_mm(right - left),
            nm_to_mm(3 * PIN_LENGTH)
        ));
    }
    let mut pins = String::new();
    let mut seen = BTreeSet::new();
    for t in part.terminals.values() {
        if !t.extra.is_empty() || t.pins.len() > 1 || t.unit.is_some() || t.unused {
            return Err(format!(
                "part {id} terminal {} uses contacts, units or unused pads schema 1 does not have",
                t.label
            ));
        }
        plain("pad", &t.pad)?;
        plain("terminal label", &t.label)?;
        if !seen.insert(t.pad.clone()) {
            return Err(format!("part {id} lands two terminals on pad {}", t.pad));
        }
        let (kind, exact) = match t.role {
            Role::Passive => ("passive", true),
            Role::Input => ("input", true),
            Role::Output => ("output", true),
            Role::PowerSource => ("power_out", true),
            Role::Supply => ("power_in", true),
            Role::ReferenceSource => ("power_out", false),
            Role::Reference => ("power_in", false),
        };
        if !exact {
            notes.push(format!(
                "KiCad has no pin type for the role {:?}: it is written {kind}, and reads back as \
                 that type's role",
                t.role
            ));
        }
        if !t.required {
            notes.push(format!(
                "{} of part {} is optional in the original; KiCad records no such flag",
                t.label, part.symbol
            ));
        }
        let on_left = t.symbol_at[0] == left;
        if two_sided && !on_left && t.symbol_at[0] != right {
            return Err(format!(
                "part {id} draws {} between its two pin columns",
                t.label
            ));
        }
        sides
            .entry(id)
            .or_default()
            .insert(t.pad.clone(), if on_left { -1 } else { 1 });
        pins.push_str(&format!(
            "        (pin {kind} line (at {} {} {}) (length {}) (name {}) (number {}))\n",
            nm_to_mm(t.symbol_at[0]),
            nm_to_mm(-t.symbol_at[1]),
            if on_left { 0 } else { 180 },
            nm_to_mm(PIN_LENGTH),
            q(&t.label),
            q(&t.pad)
        ));
    }
    let (start, end) = if two_sided {
        (left + PIN_LENGTH, right - PIN_LENGTH)
    } else {
        (left + PIN_LENGTH, left + 3 * PIN_LENGTH)
    };
    let body = format!(
        "        (rectangle (start {} {}) (end {} {}) (stroke (width 0.254) (type default)) \
         (fill (type none)))\n",
        nm_to_mm(start),
        nm_to_mm(high + PIN_LENGTH / 2),
        nm_to_mm(end),
        nm_to_mm(low - PIN_LENGTH / 2)
    );
    Ok((body, pins, notes))
}

/// One symbol definition named `name` (`Power` in the library, `Ailuros:Power` embedded in the
/// sheet): its fields, the original's provenance and model ports, and its one unit.
fn symbol_definition(name: &str, part: &Part, prefix: &str, body: &str, pins: &str) -> String {
    let unit = format!("{}_1_1", part.symbol);
    let mut text = format!(
        "    (symbol {} (in_bom yes) (on_board yes)\n",
        q(name)
    );
    let ports: Vec<String> = part
        .terminals
        .values()
        .filter_map(|t| Some(format!("{}={}", t.pad, t.model_pin.as_ref()?)))
        .collect();
    let mut properties = vec![
        ("Reference", (if prefix.is_empty() { "U" } else { prefix }).to_owned(), false),
        ("Value", part.symbol.clone(), false),
        ("Footprint", format!("{LIBRARY}:{}", part.footprint), true),
        (
            "Ailuros Origin",
            format!(
                "schema 1 library {} version {}, license {}",
                part.library, part.version, part.license
            ),
            true,
        ),
    ];
    if !ports.is_empty() {
        properties.push((MODEL_PINS_PROPERTY, ports.join(","), true));
    }
    for (key, value, hidden) in properties {
        text.push_str(&format!(
            "      (property {} {} (at 0 0 0) (effects (font (size 1.27 1.27)){}))\n",
            q(key),
            q(&value),
            if hidden { " (hide yes)" } else { "" }
        ));
    }
    text.push_str(&format!("      (symbol {}\n{body}{pins}      ))\n", q(&unit)));
    text
}

/// The part's footprint: each terminal's pad where the original puts it, round, with its land
/// and drill. A drilled pad passes through every copper layer; an undrilled one sits on its face.
fn footprint(part: &Part) -> Result<String, String> {
    let mut pads = String::new();
    let mut through = false;
    for t in part.terminals.values() {
        let size = nm_to_mm(t.diameter);
        let at = format!("(at {} {})", nm_to_mm(t.offset[0]), nm_to_mm(t.offset[1]));
        let pad = match (t.drill > 0, t.side) {
            (true, _) => {
                through = true;
                format!(
                    "  (pad {} thru_hole circle {at} (size {size} {size}) (drill {}) (layers \
                     \"*.Cu\" \"*.Mask\"))\n",
                    q(&t.pad),
                    nm_to_mm(t.drill)
                )
            }
            (false, Side::Top) => format!(
                "  (pad {} smd circle {at} (size {size} {size}) (layers \"F.Cu\" \"F.Mask\"))\n",
                q(&t.pad)
            ),
            (false, Side::Bottom) => format!(
                "  (pad {} smd circle {at} (size {size} {size}) (layers \"B.Cu\" \"B.Mask\"))\n",
                q(&t.pad)
            ),
            (false, Side::Both) => {
                return Err(format!(
                    "{} pad {} is on both faces with no drill; the original cannot say how it \
                     passes through",
                    part.footprint, t.pad
                ));
            }
        };
        pads.push_str(&pad);
    }
    Ok(format!(
        "(footprint {} (version {FOOTPRINT_VERSION}) (generator {})\n  (layer \"F.Cu\")\n  \
         (property \"Reference\" \"REF**\" (at 0 -2 0) (layer \"F.SilkS\")\n    (effects (font \
         (size 1 1) (thickness 0.15))))\n  (property \"Value\" {} (at 0 2 0) \
         (layer \"F.Fab\")\n    (effects (font (size 1 1) (thickness 0.15))))\n  (attr {})\n\
         {pads})\n",
        q(&part.footprint),
        q(GENERATOR),
        q(&part.footprint),
        if through { "through_hole" } else { "smd" }
    ))
}

/// `text` as a quoted KiCad string.
fn q(text: &str) -> String {
    write(&Node::Atom(Atom::string(text)))
}

/// Refuses `value` unless it is plain text: not blank, no control character, at most 256 bytes.
fn plain(what: &str, value: &str) -> Result<(), String> {
    if value.trim().is_empty() || value.chars().any(char::is_control) || value.len() > 256 {
        return Err(format!("{what} {value:?} is not plain text"));
    }
    Ok(())
}

/// The source family of a converted original, `electronics/schema1/<name>.json`: read by the
/// retained schema 1 reader, kept as it arrived.
pub static FAMILY: Family = Family {
    id: "ecad-schema1",
    directory: "electronics/",
    extensions: &["schema1/"],
    role: MemberRole::Source,
    operations: &["read"],
};

/// An original kept by a conversion, read through `Document::reopen`.
pub struct OriginalSource;

impl SourceHandler for OriginalSource {
    fn family(&self) -> &'static Family {
        &FAMILY
    }

    fn validate(&self, path: &str, bytes: &[u8]) -> Result<(), Error> {
        if !path.ends_with(".json") {
            return Err(Error::Unsupported {
                what: path.to_owned(),
                reason: "a converted original is kept as <name>.json".to_owned(),
            });
        }
        Document::reopen(bytes).map(|_| ()).map_err(|reason| Error::Unsupported {
            what: path.to_owned(),
            reason,
        })
    }

    fn resolve(
        &self,
        project: &ProjectId,
        bytes: &[u8],
        key: &ObjectKey,
    ) -> Result<Resolved, Error> {
        let ObjectKey::Source { .. } = key else {
            return Err(Error::Unsupported {
                what: key.kind().to_owned(),
                reason: "a converted original resolves as the file itself only".to_owned(),
            });
        };
        Document::reopen(bytes).map_err(|reason| Error::Unsupported {
            what: key.kind().to_owned(),
            reason,
        })?;
        Ok(Resolved {
            object: ObjectRef::new(
                project.clone(),
                Vec::new(),
                Discipline::Electronics,
                key.clone(),
            )?,
            revision: None,
            kind: key.kind(),
            value: None,
            links: Vec::new(),
        })
    }

    fn support(&self, bytes: &[u8]) -> Support {
        match Document::reopen(bytes) {
            Ok(_) => Support::Writable,
            Err(reason) => Support::read_only(reason),
        }
    }
}
