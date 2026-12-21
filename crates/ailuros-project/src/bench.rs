//! The native circuit bench: `bench/layout.json`, `bench/contacts.csv`, As wired vs As drawn.
//!
//! This module sits **on top of** [`lince_ecad::prototype`] and [`lince_ecad::wiring`], which
//! already own the ideal contact topology, the guarded accept/undo path and the As-wired
//! against As-drawn comparison. What it adds is the project's own portable sources and the
//! selection of which graph a run uses.
//!
//! **Two sources, two owners.** [`LayoutDoc`] (`bench/layout.json`) owns the board identity, the
//! hole positions, the conductive groups, the pitch, and each jumper's bends **by jumper ID**.
//! [`Contacts`] (`bench/contacts.csv`) owns which socket is occupied and where each jumper's two
//! ends are. A pointer to a contact in an experiment cannot change the wiring.
//!
//! **Colour is not connectivity.** A rail's printed colour is appearance. Nothing here infers an
//! electrical connection from a jumper's `rgb` or a rail's name: a hole belongs to a conductive
//! group only because the layout says so, and strips join only because a jumper's two ends sit in
//! them.
//!
//! **Contacts decide membership.** [`groups`] reads the layout and the contact table and nothing
//! else. It derives net membership even when the sheet disagrees, and it excludes jumper ends
//! when it reports component terminals: a jumper is a conductor, not a terminal of the circuit.
//!
//! **Acceptance only draws wires.** [`Proposal::accept`] wires each board group between the pin
//! anchors of a sheet that already carries every part, skips terminals the sheet already joins,
//! leaves open terminals open and never places, moves or relabels anything. It stages the wires
//! on a scratch copy through [`lince_ecad::kicad::edit::apply`], which **reopens and re-parses the
//! bytes**, and reads the sheet's groups back: a wire that would merge two board groups or leave
//! one split is a refusal, and nothing is written. Every fresh object takes its UUID from the
//! codec's one generator ([`lince_ecad::kicad::Identities`]); this module mints none. A symbol is
//! written only where the resolver has said which library symbol the part is placed from
//! ([`SymbolChoice`]), never from a reference, a prefix or a value, and a sheet rotation that is
//! not a quarter turn is refused rather than rounded.
//!
//! **An acceptance is undone as one batch.** [`Proposal::accept_undoable`] answers the edits it
//! converted together with the [`SheetEdit`]s that remove exactly the objects it minted, so undo
//! is one edit and the placements, jumper endpoints and the physical discrepancy survive it.
//!
//! **The selected source is labelled, always.** [`Selected`] carries which graph, at which
//! revision, with which probe loading and which assumptions. [`compile`] uses the authored
//! conductive groups **including mistakes** for [`Which::AsWired`] and never falls back to the
//! intended netlist: substituting As drawn would make a failed bench run appear successful.
//!
//! **A virtual build is marked.** [`Virtual::verified_by_continuity`] separates a layout that
//! was only drawn from a physical build whose strips were measured. [`Virtual::mismatch`] reports
//! a short, an open or a stranded lead whether or not a solve is available.
//!
//! **Two value dialects, both shown.** [`parse_quantity`] is the Lince value field: `1 MΩ` is one
//! megohm, because `M` is the SI mega prefix. [`spice_passive_quantity`] is the existing
//! `spice-passive/1` reader of `lince_mixed_signal`: `1M` is one *milli*ohm, because SPICE
//! spells mega `Meg` and is case-insensitive. The two disagree by nine orders of magnitude on the
//! same three characters, so both are exported and [`import_preview`] shows both readings side by
//! side rather than guessing.

use std::collections::{BTreeMap, BTreeSet};

use lince_ecad::kicad::sheet::{PinId, SheetFile, SheetGraph};
use serde::{Deserialize, Serialize};

use crate::Error;
use crate::RevisionId;
use crate::check::{Finding, Severity};
use crate::objects::{ObjectKey, ObjectRef, Quantity};

/// The schema every version 1 bench layout carries.
pub const LAYOUT_SCHEMA: &str = "ailuros.bench-layout/1";
/// The most holes one bench layout describes.
pub const MAX_HOLES: usize = 8192;
/// The most rows one contact table holds.
pub const MAX_CONTACTS: usize = 4096;

/// What a hole is drilled into. Mirrors [`lince_ecad::prototype::Surface`], which carries no
/// serde derives of its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Surface {
    Breadboard,
    Socket,
    SocketPost,
    Perfboard,
}

impl Surface {
    /// The ECAD surface this one is.
    pub fn to_ecad(self) -> lince_ecad::prototype::Surface {
        use lince_ecad::prototype::Surface as S;
        match self {
            Surface::Breadboard => S::Breadboard,
            Surface::Socket => S::Socket,
            Surface::SocketPost => S::SocketPost,
            Surface::Perfboard => S::Perfboard,
        }
    }

    /// This surface, from the ECAD one.
    pub fn from_ecad(surface: lince_ecad::prototype::Surface) -> Surface {
        use lince_ecad::prototype::Surface as S;
        match surface {
            S::Breadboard => Surface::Breadboard,
            S::Socket => Surface::Socket,
            S::SocketPost => Surface::SocketPost,
            S::Perfboard => Surface::Perfboard,
        }
    }
}

/// One hole: the conductive group it belongs to, where it is on the board and what it is in.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HoleDoc {
    /// The conductive group. Every hole of one group touches every other hole of it.
    pub group: String,
    /// Board position in integer nanometres.
    pub at: [i64; 2],
    pub surface: Surface,
}

/// One jumper's appearance, by its jumper ID. Its two ends live in the contact table.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JumperDoc {
    /// The part reference the contact table uses for this jumper's two rows.
    pub part: String,
    /// Interior control points in board nanometres. Appearance only: a bend touches nothing.
    #[serde(default)]
    pub bends: Vec<[i64; 2]>,
    /// Insulation colour. Appearance only: never a connection.
    pub rgb: [u8; 3],
}

/// `bench/layout.json`: the board a prototype is built on.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LayoutDoc {
    /// Always [`LAYOUT_SCHEMA`].
    pub schema: String,
    /// The board's own identity. Not a file name: a particular bench board needs its own
    /// verified strip pattern, and this is what names it.
    pub board: String,
    /// The hole-to-hole spacing in nanometres.
    pub pitch_nm: i64,
    /// Every hole by name.
    pub holes: BTreeMap<String, HoleDoc>,
    /// Every jumper's bends and colour, by jumper ID.
    pub jumpers: BTreeMap<u64, JumperDoc>,
    /// Solder bridges between adjacent perfboard lands, each pair in name order. Omitted when
    /// there is none, so a layout written before bridges were kept reads and writes unchanged.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub bridges: BTreeSet<[String; 2]>,
}

impl LayoutDoc {
    /// An empty board a builder fills in.
    pub fn new(board: &str, pitch_nm: i64) -> LayoutDoc {
        LayoutDoc {
            schema: LAYOUT_SCHEMA.to_string(),
            board: board.to_string(),
            pitch_nm,
            holes: BTreeMap::new(),
            jumpers: BTreeMap::new(),
            bridges: BTreeSet::new(),
        }
    }

    /// A solderless protoboard: `letters` form one strip per numbered row, and rows are isolated.
    /// This is the Commodity fixture's pattern, and nothing about it is built in: a builder can
    /// define any other pattern, pitch and conductive grouping with [`LayoutDoc::define_hole`].
    pub fn strips(
        board: &str,
        rows: u32,
        letters: &str,
        pitch_nm: i64,
    ) -> Result<LayoutDoc, Error> {
        let mut doc = LayoutDoc::new(board, pitch_nm);
        for row in 1..=rows {
            for (column, letter) in letters.chars().enumerate() {
                doc.define_hole(
                    &format!("{letter}{row}"),
                    &format!("row{row}"),
                    [column as i64 * pitch_nm, i64::from(row - 1) * pitch_nm],
                    Surface::Breadboard,
                )?;
            }
        }
        Ok(doc)
    }

    /// Add one hole to the board. A hole name is used once.
    pub fn define_hole(
        &mut self,
        name: &str,
        group: &str,
        at: [i64; 2],
        surface: Surface,
    ) -> Result<(), Error> {
        if name.trim().is_empty() || group.trim().is_empty() {
            return Err(Error::Refused(
                "a hole needs a name and a conductive group".to_string(),
            ));
        }
        if self.holes.len() >= MAX_HOLES {
            return Err(Error::Refused(format!(
                "a bench layout holds at most {MAX_HOLES} holes"
            )));
        }
        if at
            .iter()
            .any(|v| !(-lince_ecad::MAX_COORD..=lince_ecad::MAX_COORD).contains(v))
        {
            return Err(Error::Refused(format!("{name}: hole outside the board")));
        }
        if self
            .holes
            .insert(
                name.to_string(),
                HoleDoc {
                    group: group.to_string(),
                    at,
                    surface,
                },
            )
            .is_some()
        {
            return Err(Error::Refused(format!("{name}: hole name used twice")));
        }
        Ok(())
    }

    /// Declare a jumper's identity, bends and colour. Its two ends are rows of the contact table.
    pub fn define_jumper(&mut self, id: u64, jumper: JumperDoc) -> Result<(), Error> {
        if jumper.part.trim().is_empty() {
            return Err(Error::Refused(
                "a jumper needs the part reference its contact rows use".to_string(),
            ));
        }
        if self.jumpers.values().any(|j| j.part == jumper.part) {
            return Err(Error::Refused(format!(
                "{}: that jumper reference is already declared",
                jumper.part
            )));
        }
        if self.jumpers.insert(id, jumper).is_some() {
            return Err(Error::Refused(format!("jumper {id}: identity used twice")));
        }
        Ok(())
    }

    /// The part references this layout declares as jumpers.
    pub fn jumper_parts(&self) -> BTreeSet<&str> {
        self.jumpers.values().map(|j| j.part.as_str()).collect()
    }

    /// Conductor of each hole. Solder bridges join the lands permanently.
    /// With a contact table, also join the strips connected by both ends
    /// of each attached jumper. Loose ends and bends make no connection.
    pub fn conductors(&self, contacts: Option<&Contacts>) -> BTreeMap<&str, &str> {
        let mut parent: BTreeMap<&str, &str> = self.holes.values()
            .map(|h| (h.group.as_str(), h.group.as_str())).collect();
        let mut connect = |a:&str, b:&str| {
            if let (Some(left), Some(right)) = (self.holes.get(a), self.holes.get(b)) {
                join(&mut parent, &left.group, &right.group);
            }
        };
        for [a,b] in &self.bridges { connect(a,b); }
        if let Some(table) = contacts {
            for part in self.jumper_parts() {
                if let Ok([a,b]) = table.ends_of(part) { connect(&a,&b); }
            }
        }
        self.holes.iter().map(|(name,h)| {
            (name.as_str(),find(&parent,h.group.as_str()))
        }).collect()
    }

    /// Connected lands, before placing any jumpers.
    pub fn conductive_groups(&self) -> BTreeMap<&str, BTreeSet<&str>> {
        let mut groups: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
        for (name, group) in self.conductors(None) {
            groups.entry(group).or_default().insert(name);
        }
        groups
    }

    /// Read the versioned document, refusing an unknown member or a different schema.
    pub fn read(bytes: &[u8]) -> Result<LayoutDoc, Error> {
        let doc: LayoutDoc = serde_json::from_slice(bytes)
            .map_err(|e| Error::Package(format!("bench/layout.json: {e}")))?;
        doc.validate()?;
        Ok(doc)
    }

    /// Write the document as UTF-8 JSON with a trailing newline.
    pub fn write(&self) -> Result<Vec<u8>, Error> {
        self.validate()?;
        let mut bytes = serde_json::to_vec_pretty(self)
            .map_err(|e| Error::Io(format!("bench/layout.json: {e}")))?;
        bytes.push(b'\n');
        Ok(bytes)
    }

    /// Refuse a document that does not hold together.
    pub fn validate(&self) -> Result<(), Error> {
        if self.schema != LAYOUT_SCHEMA {
            return Err(Error::Unsupported {
                what: self.schema.clone(),
                reason: format!("expected {LAYOUT_SCHEMA}"),
            });
        }
        if self.board.trim().is_empty() {
            return Err(Error::Refused(
                "a bench layout needs a board identity".to_string(),
            ));
        }
        if self.pitch_nm <= 0 {
            return Err(Error::Refused(
                "a bench layout needs a positive pitch in nanometres".to_string(),
            ));
        }
        if self.holes.len() > MAX_HOLES {
            return Err(Error::Refused(format!(
                "a bench layout holds at most {MAX_HOLES} holes"
            )));
        }
        for (name, hole) in &self.holes {
            if name.trim().is_empty() || hole.group.trim().is_empty()
                || hole.at.iter().any(|v| !(-lince_ecad::MAX_COORD..=lince_ecad::MAX_COORD).contains(v)) {
                return Err(Error::Refused(format!("Invalid hole or conductive group at {name}")));
            }
        }
        for [a,b] in &self.bridges {
            let valid = self.holes.get(a).zip(self.holes.get(b)).is_some_and(|(left,right)| {
                let distance = i128::from(left.at[0].abs_diff(right.at[0]))
                    + i128::from(left.at[1].abs_diff(right.at[1]));
                a < b && left.surface == Surface::Perfboard && right.surface == Surface::Perfboard
                    && distance == i128::from(self.pitch_nm)
            });
            if !valid {
                return Err(Error::Refused(format!("Bridge {a} to {b} requires adjacent perfboard lands in name order")));
            }
        }
        let mut parts = BTreeSet::new();
        for jumper in self.jumpers.values() {
            if !parts.insert(jumper.part.as_str()) {
                return Err(Error::Refused(format!(
                    "{}: that jumper reference is declared twice",
                    jumper.part
                )));
            }
        }
        Ok(())
    }

    /// This layout, read off an ECAD bench layout. The board identity and pitch come from the
    /// project; the holes, groups and surfaces come from [`lince_ecad::prototype::Layout`].
    pub fn from_layout(
        board: &str,
        pitch_nm: i64,
        layout: &lince_ecad::prototype::Layout,
    ) -> LayoutDoc {
        LayoutDoc {
            schema: LAYOUT_SCHEMA.to_string(),
            board: board.to_string(),
            pitch_nm,
            holes: layout
                .holes()
                .iter()
                .map(|(name, hole)| {
                    (
                        name.clone(),
                        HoleDoc {
                            group: hole.group.clone(),
                            at: hole.at,
                            surface: Surface::from_ecad(hole.surface),
                        },
                    )
                })
                .collect(),
            jumpers: BTreeMap::new(),
            bridges: BTreeSet::new(),
        }
    }

    /// The ECAD bench layout this document describes: every hole in
    /// [`lince_ecad::prototype::Hole`] form, by name.
    ///
    /// [`lince_ecad::prototype::Layout`] keeps its hole map private and is built inside that
    /// crate, so this is the exact value a project-defined `Layout` holds; `lince_ecad` adopts it
    /// through its own constructor.
    pub fn to_holes(&self) -> BTreeMap<String, lince_ecad::prototype::Hole> {
        self.holes
            .iter()
            .map(|(name, hole)| {
                (
                    name.clone(),
                    lince_ecad::prototype::Hole {
                        group: hole.group.clone(),
                        at: hole.at,
                        surface: hole.surface.to_ecad(),
                    },
                )
            })
            .collect()
    }

    /// The jumper geometry this document describes, in [`lince_ecad::prototype::Jumper`] form,
    /// with each jumper's two ends taken from the contact table that owns them.
    pub fn to_jumpers(
        &self,
        contacts: &Contacts,
    ) -> Result<BTreeMap<u64, lince_ecad::prototype::Jumper>, Error> {
        let mut out = BTreeMap::new();
        for (&id, jumper) in &self.jumpers {
            let ends = contacts.ends_of(&jumper.part)?;
            out.insert(
                id,
                lince_ecad::prototype::Jumper {
                    ends,
                    bends: jumper.bends.clone(),
                    rgb: jumper.rgb,
                },
            );
        }
        Ok(out)
    }
}

/// One row of `bench/contacts.csv`: a displayed part and pin, and the socket it occupies.
#[derive(Clone, Debug, PartialEq)]
pub struct Contact {
    /// The reference as written in the file, for readability.
    pub part: String,
    /// The pin number as written in the file.
    pub pin: String,
    /// The hole it is in. The contact table owns which socket is occupied.
    pub socket: String,
    /// The stable sheet identity the displayed part and pin were resolved to at import. `None`
    /// until the sheet exists; the row is still readable and the socket still occupied.
    pub object: Option<ObjectRef>,
}

impl Contact {
    /// Its terminal label, "J1.2": the display form the comparison and the Record's net table
    /// use. Not an identity.
    pub fn label(&self) -> String {
        format!("{}.{}", self.part, self.pin)
    }
}

/// `bench/contacts.csv`: which socket each lead and each jumper end occupies.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Contacts {
    rows: Vec<Contact>,
}

impl Contacts {
    pub fn new() -> Contacts {
        Contacts::default()
    }

    pub fn rows(&self) -> &[Contact] {
        &self.rows
    }

    pub fn len(&self) -> usize {
        self.rows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// Read `part,pin,socket` rows. The header is required and exact.
    ///
    /// The displayed part and pin are kept as written and resolved to the stable sheet identity
    /// separately ([`Contacts::resolve`]); until then the association is by label, which is what
    /// the Commodity fixture gives. Ambiguity is refused, not guessed: a repeated `(part, pin)`,
    /// two leads in one socket, a missing field or a row count past [`MAX_CONTACTS`].
    pub fn read(bytes: &[u8]) -> Result<Contacts, Error> {
        let text = std::str::from_utf8(bytes)
            .map_err(|e| Error::Package(format!("bench/contacts.csv is not UTF-8: {e}")))?;
        let mut lines = text.lines().filter(|l| !l.trim().is_empty());
        match lines.next().map(str::trim) {
            Some("part,pin,socket") => (),
            Some(other) => {
                return Err(Error::Package(format!(
                    "bench/contacts.csv: expected the header part,pin,socket; found {other}"
                )));
            }
            None => return Err(Error::Package("bench/contacts.csv is empty".to_string())),
        }
        let mut rows: Vec<Contact> = Vec::new();
        // Borrow the cells for uniqueness checks. Only the returned
        // contact rows need to outlive the input buffer.
        let mut seen_pins = BTreeSet::new();
        let mut seen_sockets = BTreeMap::new();
        for (number, line) in lines.enumerate() {
            if rows.len() >= MAX_CONTACTS {
                return Err(Error::Refused(format!(
                    "bench/contacts.csv holds at most {MAX_CONTACTS} rows"
                )));
            }
            let mut fields = line.trim().split(',').map(str::trim);
            let (Some(part), Some(pin), Some(socket), None) =
                (fields.next(), fields.next(), fields.next(), fields.next())
            else {
                return Err(Error::Package(format!(
                    "bench/contacts.csv line {}: expected three fields, found {}",
                    number + 2,
                    line.split(',').count()
                )));
            };
            if part.is_empty() || pin.is_empty() || socket.is_empty() {
                return Err(Error::Package(format!(
                    "bench/contacts.csv line {}: an empty field is an ambiguous reference",
                    number + 2
                )));
            }
            if !seen_pins.insert((part, pin)) {
                return Err(Error::Refused(format!(
                    "bench/contacts.csv line {}: {part}.{pin} is already placed; a lead occupies \
                     one socket",
                    number + 2
                )));
            }
            if let Some((owner, terminal)) = seen_sockets.insert(socket, (part, pin)) {
                return Err(Error::Refused(format!(
                    "bench/contacts.csv line {}: socket {socket} already holds {owner}.{terminal}",
                    number + 2
                )));
            }
            rows.push(Contact {
                part: part.to_owned(),
                pin: pin.to_owned(),
                socket: socket.to_owned(),
                object: None,
            });
        }
        // Add protoboard writes the header before a builder seats the first
        // lead. That is a valid empty contact table, including when a sheet
        // is imported later. A missing header is still an invalid document.
        Ok(Contacts { rows })
    }

    /// Resolve each displayed part and pin to the stable sheet identity, once, at import. A row
    /// the sheet cannot answer keeps its label and no identity: the socket stays occupied and the
    /// open connection stays visible.
    pub fn resolve(&mut self, sheet: &dyn Fn(&str, &str) -> Option<ObjectRef>) {
        for row in &mut self.rows {
            row.object = sheet(&row.part, &row.pin);
        }
    }

    /// Write the table back, regenerating the displayed label of every resolved row from the
    /// project's current names, so a reference rename changes the text and nothing else. An
    /// unresolved row keeps the label it was imported with.
    ///
    /// `names` answers the part reference of an object; the pin comes from the object's key
    /// ([`ObjectKey::SheetPin`]) or, failing that, from the imported row.
    pub fn write(&self, names: &dyn Fn(&ObjectRef) -> String) -> Vec<u8> {
        let mut out = String::from("part,pin,socket\n");
        for row in &self.rows {
            let (part, pin) = match &row.object {
                Some(object) => {
                    let pin = match &object.key {
                        ObjectKey::SheetPin { pin, .. } => pin.clone(),
                        _ => row.pin.clone(),
                    };
                    (names(object), pin)
                }
                None => (row.part.clone(), row.pin.clone()),
            };
            out.push_str(&format!("{part},{pin},{}\n", row.socket));
        }
        out.into_bytes()
    }

    /// The socket a part's pin occupies.
    pub fn socket_of(&self, part: &str, pin: &str) -> Option<&str> {
        self.rows
            .iter()
            .find(|r| r.part == part && r.pin == pin)
            .map(|r| r.socket.as_str())
    }

    /// The two sockets a jumper's ends occupy, in pin order. Refused when the table does not give
    /// exactly two ends: a jumper with one end or three is an ambiguous reference.
    pub fn ends_of(&self, part: &str) -> Result<[String; 2], Error> {
        let mut ends: Vec<&Contact> = self.rows.iter().filter(|r| r.part == part).collect();
        ends.sort_by(|a, b| a.pin.cmp(&b.pin));
        match ends.as_slice() {
            [a, b] => Ok([a.socket.clone(), b.socket.clone()]),
            other => Err(Error::Refused(format!(
                "{part}: a jumper has two ends; the contact table gives {}",
                other.len()
            ))),
        }
    }

    /// Occupy a socket with a part's pin. Refused when that lead is already placed or the socket
    /// already holds another: the table owns which socket is occupied, and an ambiguous
    /// reference is never resolved by guessing.
    pub fn occupy(&mut self, part: &str, pin: &str, socket: &str) -> Result<(), Error> {
        if part.trim().is_empty() || pin.trim().is_empty() || socket.trim().is_empty() {
            return Err(Error::Refused(
                "a contact row needs a part, a pin and a socket".to_string(),
            ));
        }
        if self.rows.len() >= MAX_CONTACTS {
            return Err(Error::Refused(format!(
                "a contact table holds at most {MAX_CONTACTS} rows"
            )));
        }
        if self.socket_of(part, pin).is_some() {
            return Err(Error::Refused(format!(
                "{part}.{pin} is already placed; a lead occupies one socket"
            )));
        }
        if let Some(held) = self.rows.iter().find(|r| r.socket == socket) {
            return Err(Error::Refused(format!(
                "socket {socket} already holds {}",
                held.label()
            )));
        }
        self.rows.push(Contact {
            part: part.to_string(),
            pin: pin.to_string(),
            socket: socket.to_string(),
            object: None,
        });
        Ok(())
    }

    /// Free the socket a part's pin occupies, keeping its resolved identity out of the table.
    pub fn vacate(&mut self, part: &str, pin: &str) -> Result<String, Error> {
        let index = self
            .rows
            .iter()
            .position(|r| r.part == part && r.pin == pin)
            .ok_or_else(|| Error::Refused(format!("{part}.{pin} occupies no socket")))?;
        Ok(self.rows.remove(index).socket)
    }

    /// Move one end of a lead or jumper to another hole, answering the socket it left. The
    /// resolved identity of the row is kept: moving a wire does not rebind a terminal.
    pub fn reconnect(&mut self, part: &str, pin: &str, socket: &str) -> Result<String, Error> {
        let index = self
            .rows
            .iter()
            .position(|r| r.part == part && r.pin == pin)
            .ok_or_else(|| Error::Refused(format!("{part}.{pin} occupies no socket")))?;
        if socket.trim().is_empty() {
            return Err(Error::Refused("a contact row needs a socket".to_string()));
        }
        if let Some(held) = self
            .rows
            .iter()
            .enumerate()
            .find(|(other, r)| *other != index && r.socket == socket)
        {
            return Err(Error::Refused(format!(
                "socket {socket} already holds {}",
                held.1.label()
            )));
        }
        Ok(std::mem::replace(
            &mut self.rows[index].socket,
            socket.to_string(),
        ))
    }

    /// Every socket this table occupies, by the label that occupies it.
    pub fn occupied(&self) -> BTreeMap<&str, String> {
        self.rows
            .iter()
            .map(|r| (r.socket.as_str(), r.label()))
            .collect()
    }
}

/// The conductive sets of a build, as the component terminals in each.
///
/// Each strip of the layout is combined with the strips its jumpers join. Jumper ends are left
/// out of the result: they are the conductor, not a terminal of the circuit. Membership comes
/// from the layout and the contact table only — never from the sheet, so a disagreement with the
/// drawing is visible rather than hidden.
///
/// On the Commodity fixture this gives exactly `{J1.1, R1.1}`, `{J1.2, R1.2, R2.1}` and
/// `{J1.3, R2.2}`. Sets with no component terminal — an empty row, or a row holding only a
/// jumper end — are left out.
pub fn groups(layout: &LayoutDoc, contacts: &Contacts) -> Vec<BTreeSet<String>> {
    let hole_group = layout.conductors(Some(contacts));
    let jumpers = layout.jumper_parts();
    let mut sets: BTreeMap<&str, BTreeSet<String>> = BTreeMap::new();
    for row in contacts.rows() {
        if jumpers.contains(row.part.as_str()) {
            continue;
        }
        let Some(group) = hole_group.get(row.socket.as_str()) else {
            continue;
        };
        sets.entry(*group).or_default().insert(row.label());
    }
    sets.into_values().filter(|s| !s.is_empty()).collect()
}

fn find<'a>(parent: &BTreeMap<&'a str, &'a str>, mut of: &'a str) -> &'a str {
    while let Some(&next) = parent.get(of) {
        if next == of {
            return of;
        }
        of = next;
    }
    of
}

fn join<'a>(parent: &mut BTreeMap<&'a str, &'a str>, a: &'a str, b: &'a str) {
    let (ra, rb) = (find(parent, a), find(parent, b));
    if ra != rb {
        let (low, high) = if ra <= rb { (ra, rb) } else { (rb, ra) };
        parent.insert(high, low);
    }
}

/// Which graph a run uses.
///
/// The one type for this choice. The session resolves it and the interface's bench, sheet and
/// experiment views share it, so the solve and the partition a builder sees can never disagree
/// about which implementation is running. Its names are the Castle's button names, so a trace
/// can always say what it ran (Ailuros Workbench, "Choose what runs").
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Which {
    /// The intended circuit, from the sheet.
    #[default]
    AsDrawn,
    /// What actually touches, from the layout and contact table — mistakes included.
    AsWired,
    /// What the copper realizes, from an extraction model over the board.
    AsRouted,
}

impl Which {
    /// How it is said on a trace, and the Castle's button name for it.
    pub fn name(self) -> &'static str {
        match self {
            Which::AsDrawn => "As drawn",
            Which::AsWired => "As wired",
            Which::AsRouted => "As routed",
        }
    }

    /// How it is said on a trace. The same words as [`Which::name`].
    pub fn label(self) -> &'static str {
        self.name()
    }
}

impl std::fmt::Display for Which {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.name())
    }
}

/// What a trace is labelled with: the selected source, its revision, the probe loading in effect
/// and the assumptions behind the reading.
#[derive(Clone, Debug, PartialEq)]
pub struct Selected {
    pub which: Which,
    pub revision: RevisionId,
    /// The input resistance of the attached meter, ohms; `None` for ideal observation.
    pub probe_loading: Option<f64>,
    pub assumptions: Vec<String>,
}

impl Selected {
    /// One line naming everything a reading depends on.
    pub fn line(&self) -> String {
        let loading = match self.probe_loading {
            Some(ohms) => format!("{ohms} Ω probe"),
            None => "ideal probe".to_string(),
        };
        format!(
            "{} · revision {} · {loading} · {}",
            self.which.label(),
            self.revision.0,
            if self.assumptions.is_empty() {
                "no stated assumption".to_string()
            } else {
                self.assumptions.join("; ")
            }
        )
    }
}

/// A partition of terminal labels: one source's answer to what is connected to what.
#[derive(Clone, Debug, PartialEq)]
pub struct Partitions {
    pub revision: RevisionId,
    pub groups: Vec<BTreeSet<String>>,
}

/// A compiled bench run: the selected graph, its solver nodes and elements, and what could not
/// be compiled, reported at its terminals.
#[derive(Clone, Debug, PartialEq)]
pub struct Compiled {
    pub selected: Selected,
    /// The conductive sets the run uses, as component terminal labels.
    pub groups: Vec<BTreeSet<String>>,
    /// Terminal label to solver node. Node 0 is the reference when one is named.
    pub nodes: BTreeMap<String, lince_network_solver::Node>,
    /// The reference node, when the selection named one.
    pub reference: Option<lince_network_solver::Node>,
    /// One element per modelled two-terminal part.
    pub elements: Vec<lince_network_solver::Element>,
    /// What had no model, each at its own terminals.
    pub unresolved: Vec<Finding>,
    next_element: lince_network_solver::ElementId,
    loaded: BTreeSet<[String; 2]>,
}

impl Compiled {
    /// The node a terminal sits on.
    pub fn node_of(&self, terminal: &str) -> Option<lince_network_solver::Node> {
        self.nodes.get(terminal).copied()
    }

    /// Attach an instrument's electrical load to the compiled circuit, once.
    ///
    /// A loaded meter changes the circuit **once**: a second attachment of the same two contacts
    /// is refused, so resizing a view or opening a second display cannot duplicate the load. An
    /// ideal instrument adds nothing and returns `None`. A terminal the compiled graph does not
    /// have leaves the probe unbound ([`Instrument::unbound`]) rather than silently dropped.
    /// Answers the id of the element added, or `None` for an ideal instrument.
    pub fn attach(
        &mut self,
        instrument: &Instrument,
    ) -> Result<Option<lince_network_solver::ElementId>, Error> {
        let Some(relative) = instrument.loads() else {
            return Ok(None);
        };
        let terminals = instrument.terminals();
        let [plus, minus] = terminals.as_slice() else {
            return Err(Error::Refused(
                "an electrical load needs exactly two contacts".to_string(),
            ));
        };
        let mut key = [(*plus).to_string(), (*minus).to_string()];
        key.sort();
        let (Some(a), Some(b)) = (self.node_of(plus), self.node_of(minus)) else {
            return Err(Error::Refused(format!(
                "{plus} or {minus} is not a contact of the {} graph; its probe is unbound",
                self.selected.which.label()
            )));
        };
        if !self.loaded.insert(key) {
            return Err(Error::Refused(format!(
                "{plus}/{minus} already carries this instrument's load; a loaded meter changes \
                 the circuit once"
            )));
        }
        self.next_element += 1;
        let id = self.next_element;
        self.elements.push(lince_network_solver::Element {
            id,
            a,
            b,
            model: relative.model,
        });
        Ok(Some(id))
    }
}

/// Compile the selected graph into solver nodes and elements.
///
/// [`Which::AsWired`] uses the authored conductive groups, including mistakes: it never falls
/// back to `drawn`, because substituting the intended netlist would make a failed bench run
/// appear successful. [`Which::AsRouted`] needs an extraction model; without one the operation is
/// unavailable rather than approximated.
///
/// `values` gives each two-terminal part's resistance by its part reference. A part the project
/// has no model for produces a finding at its own terminals and no element.
pub fn compile(
    which: Which,
    layout: &LayoutDoc,
    contacts: &Contacts,
    drawn: &Partitions,
    routed: Option<&Partitions>,
    values: &BTreeMap<String, Quantity>,
    reference_terminal: Option<&str>,
    selected: Selected,
) -> Result<Compiled, Error> {
    if selected.which != which {
        return Err(Error::Refused(format!(
            "the trace is labelled {} but {} was compiled",
            selected.which.label(),
            which.label()
        )));
    }
    let groups = match which {
        Which::AsWired => groups(layout, contacts),
        Which::AsDrawn => drawn.groups.clone(),
        Which::AsRouted => routed
            .ok_or(Error::Unavailable {
                capability: "as-routed-extraction",
                reason: "As routed needs a board with an extraction model; no extracted \
                             partition was supplied"
                    .to_string(),
            })?
            .groups
            .clone(),
    };
    let mut nodes: BTreeMap<String, lince_network_solver::Node> = BTreeMap::new();
    let reference_group =
        reference_terminal.and_then(|t| groups.iter().position(|group| group.contains(t)));
    if let (Some(terminal), None) = (reference_terminal, reference_group) {
        return Err(Error::Refused(format!(
            "{terminal} is not a contact of the {} graph, so it cannot be the reference",
            which.label()
        )));
    }
    // The reference group is node 0; the others take 1, 2, 3 … in group order. With no named
    // reference the groups take 0, 1, 2 … and the caller names one before solving.
    let mut next_node: lince_network_solver::Node = 0;
    for (index, group) in groups.iter().enumerate() {
        let node = if Some(index) == reference_group {
            0
        } else {
            next_node += 1;
            if reference_group.is_some() {
                next_node
            } else {
                next_node - 1
            }
        };
        for terminal in group {
            nodes.insert(terminal.clone(), node);
        }
    }
    let mut terminals_of: BTreeMap<&str, Vec<&String>> = BTreeMap::new();
    for terminal in nodes.keys() {
        if let Some((part, _)) = terminal.split_once('.') {
            terminals_of.entry(part).or_default().push(terminal);
        }
    }
    let mut elements = Vec::new();
    let mut unresolved = Vec::new();
    let mut next_element: lince_network_solver::ElementId = 0;
    for (part, leads) in terminals_of {
        let objects: Vec<ObjectRef> = leads
            .iter()
            .filter_map(|label| contact_object(contacts, label.as_str()))
            .collect();
        let Some(ohms) = values.get(part) else {
            unresolved.push(Finding {
                id: "bench.component-model.blocked",
                severity: Severity::Error,
                objects: objects.clone(),
                expected: None,
                observed: None,
                evidence: Vec::new(),
                text: format!("{part} has no value or model in this project"),
            });
            continue;
        };
        let [a, b] = leads.as_slice() else {
            unresolved.push(Finding {
                id: "bench.two-terminal.blocked",
                severity: Severity::Error,
                objects,
                expected: None,
                observed: None,
                evidence: Vec::new(),
                text: format!(
                    "{part} has {} connected terminals; this bench compiles two-terminal \
                     passives only",
                    leads.len()
                ),
            });
            continue;
        };
        if ohms.value <= 0.0 || !ohms.value.is_finite() {
            unresolved.push(Finding {
                id: "bench.component-value.failed",
                severity: Severity::Error,
                objects,
                expected: None,
                observed: Some(ohms.clone()),
                evidence: Vec::new(),
                text: format!("{part}: {} is not a usable resistance", ohms.text),
            });
            continue;
        }
        next_element += 1;
        elements.push(lince_network_solver::Element {
            id: next_element,
            a: nodes[*a],
            b: nodes[*b],
            model: lince_network_solver::Model::Resistor { ohms: ohms.value },
        });
    }
    Ok(Compiled {
        selected,
        groups,
        nodes,
        reference: reference_group.map(|_| 0_u64),
        elements,
        unresolved,
        next_element,
        loaded: BTreeSet::new(),
    })
}

fn contact_object(contacts: &Contacts, label: &str) -> Option<ObjectRef> {
    contacts
        .rows()
        .iter()
        .find(|r| r.label() == label)
        .and_then(|r| r.object.clone())
}

/// One write to a KiCad sheet, as a proposal describes it before it is accepted.
///
/// This is the typed intermediate: a preview holds these, and [`SheetEdit::to_kicad`] turns each
/// into the codec's own [`lince_ecad::kicad::edit::Edit`] when a builder accepts. Nothing here
/// writes a file, and a newly authored wire, junction or label takes its UUID from the codec's
/// one generator ([`lince_ecad::kicad::Identities`]) rather than from anything this module mints.
///
/// **Each of these is written, and each names what it needs.** The codec writes
/// [`lince_ecad::kicad::edit::Change::AddSymbol`] and
/// [`lince_ecad::kicad::edit::Change::AddLabel`] as well as the
/// [`lince_ecad::kicad::edit::Change::MovePlacement`] and
/// [`lince_ecad::kicad::edit::Change::RenameLabel`] of objects that already exist. A new symbol
/// still needs a library symbol to be placed from, and a contact table holds part references and
/// sockets only, so a `PlaceSymbol` with no [`SymbolChoice`] is refused naming the part and the
/// resolver that has to supply it — not because the codec cannot write it.
#[derive(Clone, Debug, PartialEq)]
pub enum SheetEdit {
    /// Put a symbol instance at a sheet position, in nanometres.
    PlaceSymbol {
        /// The project-relative sheet file.
        file: String,
        /// The reference the proposal staged. It is the reference designator a new instance is
        /// written with, and the codec refuses one that is already placed, by name.
        part: String,
        /// The existing symbol instance's UUID. `Some` moves that instance; `None` adds one.
        symbol: Option<String>,
        /// The library symbol a new instance is placed from. `None` means the resolver has not
        /// said which one this part uses, and an added symbol is refused rather than guessed.
        /// Ignored when `symbol` names an instance: moving a part does not re-choose its symbol.
        choice: Option<SymbolChoice>,
        at: [i64; 2],
        /// Sheet rotation in millidegrees. The sheet format allows quarter turns only.
        rotation_mdeg: i32,
    },
    /// Draw a wire between two sheet positions.
    Wire {
        /// The project-relative sheet file.
        file: String,
        from: [i64; 2],
        to: [i64; 2],
    },
    /// Place a junction dot.
    ///
    /// **A dot marks a node where three or more conductors meet.** Two wire ends joining need
    /// none — the join is the connection — and a crossing left without a dot does not connect.
    /// That is what keeps a crossing, a junction, a label, a bus, an intentional open pin and a
    /// dangling end distinguishable on the generated sheet: a reader can tell a real three-way
    /// node from a plain end-to-end join only because a dot is never written for the second.
    Junction {
        /// The project-relative sheet file.
        file: String,
        at: [i64; 2],
    },
    /// Carry an intended net name on a global label.
    ///
    /// **A global label joins by text.** Every global label spelling `VIN` is one net, so the
    /// exact names the Record authors — `VIN`, `SENSE` and `RET` — are written as they are given
    /// and never normalised, shortened or case-folded: changing a letter changes which terminals
    /// are one net.
    GlobalLabel {
        /// The project-relative sheet file.
        file: String,
        name: String,
        /// The existing label's UUID. `Some` renames that label in place; `None` adds one.
        label: Option<String>,
        at: [i64; 2],
        /// Sheet rotation in millidegrees, so a label can face the wire it sits on. Zero is
        /// unturned, and the sheet format allows quarter turns only.
        rotation_mdeg: i32,
    },
    /// Remove a placed symbol, which is how an accepted placement is undone.
    RemoveSymbol {
        /// The project-relative sheet file.
        file: String,
        /// The instance to remove.
        uuid: String,
    },
    /// Remove a label, which is how an accepted net name is undone.
    RemoveLabel {
        /// The project-relative sheet file.
        file: String,
        /// The label to remove.
        uuid: String,
    },
    /// Remove a wire.
    RemoveWire {
        /// The project-relative sheet file.
        file: String,
        /// The wire to remove.
        uuid: String,
    },
    /// Remove a junction dot.
    RemoveJunction {
        /// The project-relative sheet file.
        file: String,
        /// The junction to remove.
        uuid: String,
    },
}

/// The library symbol a part is placed from: everything
/// [`lince_ecad::kicad::edit::Change::AddSymbol`] needs that a position does not give.
///
/// **The resolver supplies this.** A bench proposal reads the board and the contact table, and a
/// contact table holds part references and sockets — it has no library symbol in it. So nothing
/// here derives a `lib_id` from a reference, a designator prefix or a value: a part the resolver
/// has not answered for has no library symbol chosen, and the proposal says so by name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SymbolChoice {
    /// `Nickname:Name` of the library symbol. When the sheet's own `lib_symbols` lacks it,
    /// `AddSymbol` copies the definition there from the project symbol library the nickname
    /// names, so the placement has its pin anchors; a symbol neither defines is refused, because
    /// the partition would silently lose its terminals.
    pub lib_id: String,
    /// The selected package, when the bench resolved one.
    pub footprint: Option<String>,
    /// The `Value` property the placement carries.
    pub value: String,
    /// Which unit of a multi-unit symbol. At least one: the codec refuses zero by name.
    pub unit: u8,
}

/// A sheet rotation this codec writes: the sheet format allows quarter turns.
pub const QUARTER_TURN_MDEG: i32 = 90_000;

impl SheetEdit {
    /// The project-relative file this edit addresses.
    pub fn file(&self) -> &str {
        match self {
            SheetEdit::PlaceSymbol { file, .. }
            | SheetEdit::Wire { file, .. }
            | SheetEdit::Junction { file, .. }
            | SheetEdit::GlobalLabel { file, .. }
            | SheetEdit::RemoveSymbol { file, .. }
            | SheetEdit::RemoveLabel { file, .. }
            | SheetEdit::RemoveWire { file, .. }
            | SheetEdit::RemoveJunction { file, .. } => file,
        }
    }

    /// The KiCad writer's edit for this proposal. A fresh object is given a fresh UUID here,
    /// never reusing an existing one.
    ///
    /// Refused, by name and with the reason, when: the file is not a schematic sheet, a
    /// coordinate leaves the sheet, a rotation is not a quarter turn, or a symbol would be added
    /// for a part the resolver has chosen no library symbol for.
    pub fn to_kicad(
        &self,
        identities: &mut lince_ecad::kicad::Identities,
    ) -> Result<lince_ecad::kicad::edit::Edit, Error> {
        use lince_ecad::kicad::edit::{Change, Edit as KicadEdit, Target};
        use lince_ecad::kicad::sheet::LabelKind;

        let file = self.file().to_string();
        // Every construct below is a schematic one. A bench proposal never addresses a board
        // placement, so it can never imply a change of side — the one footprint edit whose side
        // the codec requires to stay put, because KiCad bakes the mirror into every pad
        // coordinate. Naming the wrong file is the only way a side could come into it, and that
        // is refused here rather than handed to a writer that would reject it.
        if !file.ends_with(".kicad_sch") {
            return Err(Error::Unsupported {
                what: file.clone(),
                reason: "a bench proposal writes wires, junctions and labels to a schematic \
                         sheet; it never places or moves a footprint, so it cannot change which \
                         side a part is on"
                    .to_string(),
            });
        }
        for point in self.points() {
            if point
                .iter()
                .any(|v| !(-lince_ecad::MAX_COORD..=lince_ecad::MAX_COORD).contains(v))
            {
                return Err(Error::Refused(format!(
                    "{file}: [{}, {}] is off the sheet",
                    point[0], point[1]
                )));
            }
        }
        match self {
            SheetEdit::PlaceSymbol {
                symbol,
                choice,
                at,
                rotation_mdeg,
                part,
                ..
            } => {
                quarter_turn(*rotation_mdeg, part)?;
                match (symbol, choice) {
                    // An instance the sheet already has is moved, which is what this has always
                    // meant.
                    (Some(uuid), _) => Ok(KicadEdit {
                        file,
                        target: Target::Symbol { uuid: uuid.clone() },
                        change: Change::MovePlacement {
                            to: *at,
                            rotation_mdeg: *rotation_mdeg,
                        },
                    }),
                    // A part with a chosen library symbol is placed, with the part reference as
                    // its reference designator and a fresh identity from the codec's generator.
                    (None, Some(choice)) => Ok(KicadEdit {
                        file,
                        target: Target::Root,
                        change: Change::AddSymbol {
                            lib_id: choice.lib_id.clone(),
                            footprint: choice.footprint.clone(),
                            reference: part.clone(),
                            value: choice.value.clone(),
                            at: *at,
                            rotation_mdeg: *rotation_mdeg,
                            unit: choice.unit,
                            uuid: identities.next(),
                        },
                    }),
                    (None, None) => Err(Error::Unsupported {
                        what: format!("place the new symbol {part}"),
                        reason: format!(
                            "the resolver has not said which library symbol {part} is placed \
                             from; a contact table holds part references and sockets and no \
                             library symbol, so that choice is supplied rather than inferred from \
                             the reference"
                        ),
                    }),
                }
            }
            SheetEdit::Wire { from, to, .. } => Ok(KicadEdit {
                file,
                target: Target::Root,
                change: Change::AddWire {
                    from: *from,
                    to: *to,
                    uuid: identities.next(),
                },
            }),
            SheetEdit::Junction { at, .. } => Ok(KicadEdit {
                file,
                target: Target::Root,
                change: Change::AddJunction {
                    at: *at,
                    uuid: identities.next(),
                },
            }),
            SheetEdit::GlobalLabel {
                name,
                label,
                at,
                rotation_mdeg,
                ..
            } => {
                quarter_turn(*rotation_mdeg, name)?;
                match label {
                    // Renaming keeps the label where it is, and the terminals keep their
                    // identities.
                    Some(uuid) => Ok(KicadEdit {
                        file,
                        target: Target::Label { uuid: uuid.clone() },
                        change: Change::RenameLabel { text: name.clone() },
                    }),
                    // The text is written exactly as the proposal names it: a global label joins
                    // every other one spelling the same thing.
                    None => Ok(KicadEdit {
                        file,
                        target: Target::Root,
                        change: Change::AddLabel {
                            kind: LabelKind::Global,
                            text: name.clone(),
                            at: *at,
                            rotation_mdeg: *rotation_mdeg,
                            uuid: identities.next(),
                        },
                    }),
                }
            }
            SheetEdit::RemoveSymbol { uuid, .. } => Ok(KicadEdit {
                file,
                target: Target::Symbol { uuid: uuid.clone() },
                change: Change::RemoveSymbol,
            }),
            SheetEdit::RemoveLabel { uuid, .. } => Ok(KicadEdit {
                file,
                target: Target::Label { uuid: uuid.clone() },
                change: Change::RemoveLabel,
            }),
            SheetEdit::RemoveWire { uuid, .. } => Ok(KicadEdit {
                file,
                target: Target::Wire { uuid: uuid.clone() },
                change: Change::RemoveWire,
            }),
            SheetEdit::RemoveJunction { uuid, .. } => Ok(KicadEdit {
                file,
                target: Target::Junction { uuid: uuid.clone() },
                change: Change::RemoveJunction,
            }),
        }
    }

    /// The edit that undoes this one, given the edit [`SheetEdit::to_kicad`] wrote for it.
    ///
    /// **The written edit is what names a fresh identity.** A new symbol, wire, junction or label
    /// takes its UUID from the codec's generator during the conversion, so the undo of an
    /// addition can only be stated once that conversion has happened; `written` carries it and
    /// nothing here mints a second one. [`to_kicad_undoable`] pairs the two for a whole proposal.
    ///
    /// `None` is a stated absence, not an oversight:
    ///
    /// - a **move** and a **rename** are not inverted, because the position, rotation or text the
    ///   object had is the sheet's and the proposal never read it;
    /// - a **removal** is not inverted, because the codec deletes the construct and the proposal
    ///   does not carry the bytes it held.
    pub fn inverse(&self, written: &lince_ecad::kicad::edit::Edit) -> Option<SheetEdit> {
        use lince_ecad::kicad::edit::Change;

        let file = self.file().to_string();
        let uuid = written.change.mints()?.to_string();
        match (self, &written.change) {
            (SheetEdit::PlaceSymbol { .. }, Change::AddSymbol { .. }) => {
                Some(SheetEdit::RemoveSymbol { file, uuid })
            }
            (SheetEdit::GlobalLabel { .. }, Change::AddLabel { .. }) => {
                Some(SheetEdit::RemoveLabel { file, uuid })
            }
            (SheetEdit::Wire { .. }, Change::AddWire { .. }) => {
                Some(SheetEdit::RemoveWire { file, uuid })
            }
            (SheetEdit::Junction { .. }, Change::AddJunction { .. }) => {
                Some(SheetEdit::RemoveJunction { file, uuid })
            }
            _ => None,
        }
    }

    /// Every sheet coordinate this edit names.
    fn points(&self) -> Vec<[i64; 2]> {
        match self {
            SheetEdit::PlaceSymbol { at, .. }
            | SheetEdit::Junction { at, .. }
            | SheetEdit::GlobalLabel { at, .. } => vec![*at],
            SheetEdit::Wire { from, to, .. } => vec![*from, *to],
            // A removal names an object, not a position.
            SheetEdit::RemoveSymbol { .. }
            | SheetEdit::RemoveLabel { .. }
            | SheetEdit::RemoveWire { .. }
            | SheetEdit::RemoveJunction { .. } => Vec::new(),
        }
    }
}

/// Refuse a rotation the sheet format cannot carry, naming the object rather than rounding it.
fn quarter_turn(rotation_mdeg: i32, what: &str) -> Result<(), Error> {
    if rotation_mdeg % QUARTER_TURN_MDEG != 0 {
        return Err(Error::Refused(format!(
            "{what}: {rotation_mdeg} millidegrees is not a quarter turn; the sheet format allows \
             multiples of {QUARTER_TURN_MDEG} only, and this is not rounded to one"
        )));
    }
    Ok(())
}

/// The writer's edits for a whole proposal, in order, from one identity generator.
///
/// All or nothing: the first refusal stops the conversion and no edit is returned, so a proposal
/// that is partly writable is never half written. Bounded by the codec's own
/// [`lince_ecad::kicad::edit::MAX_EDITS`].
///
/// **Apply these once.** Each result is exactly a `crate::session::Edit::Sheet` payload, and the
/// session stages and compares them as one guarded journal edit; applying them again would draw
/// the same change set twice.
pub fn to_kicad(
    edits: &[SheetEdit],
    identities: &mut lince_ecad::kicad::Identities,
) -> Result<Vec<lince_ecad::kicad::edit::Edit>, Error> {
    if edits.len() > lince_ecad::kicad::edit::MAX_EDITS {
        return Err(Error::Refused(format!(
            "{} edits exceeds the {} the codec writes in one change set",
            edits.len(),
            lince_ecad::kicad::edit::MAX_EDITS
        )));
    }
    edits.iter().map(|edit| edit.to_kicad(identities)).collect()
}

/// The writer's edits for a whole proposal, with the batch that undoes them.
///
/// The second list is in reverse order: the last object written is the first one removed, so a
/// junction is taken off a wire before the wire goes, and a symbol's placement outlives the wires
/// that reach it for exactly as long as it takes to remove them. Applied as one
/// [`crate::session::Edit::Batch`], it is one undo.
///
/// All or nothing, like [`to_kicad`]: the first refusal stops the conversion and neither list is
/// returned. An edit the codec has no reverse for is left out of the undo batch and named by
/// [`SheetEdit::inverse`], which states why.
pub fn to_kicad_undoable(
    edits: &[SheetEdit],
    identities: &mut lince_ecad::kicad::Identities,
) -> Result<(Vec<lince_ecad::kicad::edit::Edit>, Vec<SheetEdit>), Error> {
    let written = to_kicad(edits, identities)?;
    let mut undo: Vec<SheetEdit> = edits
        .iter()
        .zip(&written)
        .filter_map(|(edit, kicad)| edit.inverse(kicad))
        .collect();
    undo.reverse();
    Ok((written, undo))
}

/// A sheet proposed from a wired board: the board's partition and the parts it seats. Nothing is
/// written until [`Proposal::accept`] is called, and acceptance only draws wires.
#[derive(Clone, Debug, PartialEq)]
pub struct Proposal {
    /// The board's conductive sets of two or more component terminals, as terminal labels.
    pub groups: Vec<BTreeSet<String>>,
    /// The parts the board seats, by reference, each with a suggested sheet column for a part a
    /// builder still has to draw. Acceptance never places or moves a symbol: a part the sheet does
    /// not carry is refused by name.
    pub symbols: BTreeMap<String, [i64; 2]>,
    /// Terminals the board leaves alone: alone on a strip, or a lead seated in no hole. They are
    /// never wired and never marked unconnected, so a partly wired prototype stays savable and
    /// these stay unresolved.
    pub open: Vec<String>,
}

impl Proposal {
    /// The board's whole partition: every group, and each open terminal as a group of its own.
    pub fn partition(&self) -> Vec<BTreeSet<String>> {
        let mut parts = self.groups.clone();
        parts.extend(self.open.iter().map(|t| BTreeSet::from([t.clone()])));
        parts
    }

    /// Explicit acceptance, and only explicit acceptance, produces the sheet writes: wires between
    /// pin anchors on `sheet`, whose parsed contents are `file`.
    ///
    /// - **Wires only, between pin anchors.** Each group is one run: every terminal the sheet does
    ///   not already join to an earlier one of the group is wired from the last anchor drawn to
    ///   its own anchor ([`SheetFile::terminal_at`]). A terminal the sheet already joins is
    ///   skipped, so accepting twice draws nothing the second time.
    /// - **Nothing moves.** No symbol is placed, moved or chosen, and no label is added, moved or
    ///   renamed: the builder's layout and names are theirs.
    /// - **Open stays open.** A terminal alone on a strip or seated in no hole is never wired.
    /// - **Every part must be on the sheet.** A part the board seats and the sheet does not carry
    ///   is refused by name; no library symbol is guessed.
    /// - **Checked before it is answered.** A sheet that already joins what the board keeps apart
    ///   is refused. The wires are then staged on a scratch copy and the sheet read back: the
    ///   acceptance is refused when it would merge two board groups (a wire crossing another pin)
    ///   or leave one split.
    pub fn accept(&self, sheet: &str, file: &SheetFile) -> Result<Vec<SheetEdit>, Error> {
        let missing: Vec<&str> = self
            .symbols
            .keys()
            .map(String::as_str)
            .filter(|part| !file.symbols().iter().any(|s| s.reference == *part))
            .collect();
        if !missing.is_empty() {
            return Err(Error::Refused(format!(
                "{} {} on the board and not on {sheet}: seat a part through Parts, which places \
                 its symbol with its leads, or draw it with Place symbol; acceptance never places, \
                 moves or guesses a symbol",
                missing.join(", "),
                if missing.len() == 1 { "is" } else { "are" }
            )));
        }
        let parts = self.partition();
        let graph = file.graph().map_err(Error::Refused)?;
        if let Some((a, b)) = merged(file, &graph, &parts)? {
            return Err(Error::Refused(format!(
                "{sheet} already joins {a} and {b}, which the board keeps apart; acceptance only \
                 adds wires, so remove that connection or rewire the board first"
            )));
        }

        let mut routes = lince_ecad::kicad::sheet::WireRoutes::new(file)
            .map_err(Error::Refused)?;
        let mut edits = Vec::new();
        for group in parts.iter().filter(|part| part.len() > 1) {
            let mut joined: BTreeSet<String> = BTreeSet::new();
            let mut previous: Option<[i64; 2]> = None;
            for terminal in group {
                let key = graph
                    .group_of(&pin_of(file, terminal)?)
                    .map_or_else(|| terminal.clone(), |index| format!("sheet group {index}"));
                if !joined.insert(key) {
                    continue;
                }
                let (reference, number) = terminal_name(terminal)?;
                let at = file
                    .terminal_at(reference, number)
                    .map_err(Error::Refused)?;
                if let Some(from) = previous {
                    for (start, end) in routes.between(from, at).map_err(Error::Refused)? {
                        edits.push(SheetEdit::Wire {
                            file: sheet.to_string(),
                            from: start,
                            to: end,
                        });
                    }
                }
                previous = Some(at);
            }
        }
        if edits.is_empty() {
            return Ok(edits);
        }

        // Stage on a scratch copy and read the sheet back before answering.
        let mut scratch = lince_ecad::kicad::Identities::seeded("bench acceptance scratch");
        let written = to_kicad(&edits, &mut scratch)?;
        let mut sources = BTreeMap::from([(sheet.to_string(), file.source().clone())]);
        let staged = lince_ecad::kicad::edit::apply(&mut sources, &written).map_err(|refused| {
            Error::Refused(format!(
                "{sheet}: the proposed wires were refused on a scratch copy, so nothing was \
                 written: {refused}"
            ))
        })?;
        let bytes = staged
            .bytes
            .get(sheet)
            .map_or(file.bytes(), Vec::as_slice);
        let after = SheetFile::parse(sheet, bytes).map_err(Error::Refused)?;
        let drawn = after.graph().map_err(Error::Refused)?;
        if let Some((a, b)) = merged(&after, &drawn, &parts)? {
            return Err(Error::Refused(format!(
                "a proposed wire would join {a} and {b}, which the board keeps apart (it crosses \
                 another pin); draw that net with Connect instead"
            )));
        }
        for group in parts.iter().filter(|part| part.len() > 1) {
            let held = group
                .iter()
                .map(|terminal| -> Result<Option<usize>, Error> {
                    Ok(drawn.group_of(&pin_of(&after, terminal)?))
                })
                .collect::<Result<Vec<Option<usize>>, Error>>()?;
            if held.first().copied().flatten().is_none() || held.iter().any(|g| *g != held[0]) {
                let each: Vec<&str> = group.iter().map(String::as_str).collect();
                return Err(Error::Refused(format!(
                    "the proposed wires would leave {} apart on {sheet}, which the board joins; \
                     nothing was written",
                    each.join(", ")
                )));
            }
        }
        Ok(edits)
    }

    /// Accept, and answer the writer's edits together with the batch that undoes them.
    ///
    /// This is the undoable acceptance: [`to_kicad_undoable`] mints every fresh identity from the
    /// codec's one generator and names those identities in the reverse batch, so an acceptance is
    /// undone as one edit and nothing has to be re-derived from the board to do it. The
    /// placements, jumper endpoints and the physical discrepancy are the board's and the contact
    /// table's, so undoing the sheet writes leaves all three exactly as they were.
    pub fn accept_undoable(
        &self,
        sheet: &str,
        file: &SheetFile,
        identities: &mut lince_ecad::kicad::Identities,
    ) -> Result<(Vec<lince_ecad::kicad::edit::Edit>, Vec<SheetEdit>), Error> {
        to_kicad_undoable(&self.accept(sheet, file)?, identities)
    }
}

/// The sheet column spacing a proposal suggests for parts still to be drawn, nanometres (10 mm).
pub const PROPOSED_ROW_NM: i64 = 10_000_000;

/// A terminal label's part and pin: `R1.2` is `("R1", "2")`.
fn terminal_name(label: &str) -> Result<(&str, &str), Error> {
    label
        .split_once('.')
        .filter(|(part, pin)| !part.is_empty() && !pin.is_empty())
        .ok_or_else(|| Error::Refused(format!("{label} is not a PART.PIN terminal")))
}

/// The root-sheet pin a terminal label names, on whichever unit of the part draws that pin.
fn pin_of(file: &SheetFile, label: &str) -> Result<PinId, Error> {
    let (reference, number) = terminal_name(label)?;
    for symbol in file.symbols().iter().filter(|s| s.reference == reference) {
        let anchors = file.pin_anchors(symbol).map_err(Error::Refused)?;
        if anchors.iter().any(|(pin, _, _)| pin == number) {
            return Ok(PinId::root(&symbol.uuid, number));
        }
    }
    Err(Error::Refused(format!(
        "{} draws no pin {label}",
        file.source().file()
    )))
}

/// The first two terminals of different board groups that one sheet group joins.
fn merged(
    file: &SheetFile,
    graph: &SheetGraph,
    parts: &[BTreeSet<String>],
) -> Result<Option<(String, String)>, Error> {
    let mut owner: BTreeMap<usize, (usize, &String)> = BTreeMap::new();
    for (index, part) in parts.iter().enumerate() {
        for terminal in part {
            let Some(group) = graph.group_of(&pin_of(file, terminal)?) else {
                continue;
            };
            match owner.get(&group) {
                Some((at, seen)) if *at != index => {
                    return Ok(Some(((*seen).clone(), terminal.clone())));
                }
                Some(_) => {}
                None => {
                    owner.insert(group, (index, terminal));
                }
            }
        }
    }
    Ok(None)
}

/// Propose a sheet from a wired board. Preview only: the board's groups, the parts it seats and
/// the terminals it leaves open.
///
/// [`groups`] answers a terminal alone on its strip as a set of one; here that terminal is open,
/// beside every lead the contact table seats in no hole. A jumper is a conductor, never a part.
pub fn propose_sheet(layout: &LayoutDoc, contacts: &Contacts) -> Proposal {
    let (sets, alone): (Vec<_>, Vec<_>) = groups(layout, contacts)
        .into_iter()
        .partition(|set| set.len() > 1);
    let seated: BTreeSet<String> = sets.iter().chain(&alone).flatten().cloned().collect();
    let jumpers = layout.jumper_parts();
    let mut open: Vec<String> = alone.into_iter().flatten().collect();
    open.extend(
        contacts
            .rows()
            .iter()
            .filter(|r| !jumpers.contains(r.part.as_str()))
            .map(Contact::label)
            .filter(|label| !seated.contains(label)),
    );
    open.sort();
    open.dedup();
    let mut symbols = BTreeMap::new();
    let mut parts: Vec<&str> = contacts
        .rows()
        .iter()
        .map(|r| r.part.as_str())
        .filter(|p| !jumpers.contains(p))
        .collect();
    parts.sort_unstable();
    parts.dedup();
    for (column, part) in parts.into_iter().enumerate() {
        symbols.insert(part.to_string(), [column as i64 * PROPOSED_ROW_NM, 0]);
    }
    Proposal {
        groups: sets,
        symbols,
        open,
    }
}

/// Whether a build is only drawn or was measured.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Virtual {
    /// `false` marks a virtual layout: the strips were authored, never measured. `true` marks a
    /// physical build whose conductive groups were confirmed by continuity measurements.
    pub verified_by_continuity: bool,
}

/// What kind of disagreement a build has with its drawing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MismatchKind {
    /// Terminals of different intended nets share one conductor.
    Short,
    /// Terminals of one intended net sit on different conductors.
    Open,
    /// A terminal the board connects to nothing.
    Stranded,
}

/// One disagreement between what is wired and what is drawn.
#[derive(Clone, Debug, PartialEq)]
pub struct Mismatch {
    pub kind: MismatchKind,
    /// The terminals involved, so a view can highlight both ends.
    pub terminals: Vec<String>,
    /// Whether the wired side was confirmed by measurement.
    pub verified_by_continuity: bool,
    pub text: String,
}

impl Virtual {
    /// Compare what is wired with what is drawn.
    ///
    /// Reported whether or not a solve is available: a short that makes two observation points
    /// share a conductor is shown even when the numbers can still be computed.
    pub fn mismatch(
        &self,
        wired: &[BTreeSet<String>],
        drawn: &[BTreeSet<String>],
    ) -> Vec<Mismatch> {
        let mut out = Vec::new();
        let intended: BTreeMap<&str, usize> = drawn
            .iter()
            .enumerate()
            .flat_map(|(index, group)| group.iter().map(move |t| (t.as_str(), index)))
            .collect();
        for group in wired {
            let mut nets: BTreeMap<usize, Vec<&str>> = BTreeMap::new();
            let mut stranded = Vec::new();
            for terminal in group {
                match intended.get(terminal.as_str()) {
                    Some(&net) => nets.entry(net).or_default().push(terminal.as_str()),
                    None => stranded.push(terminal.as_str()),
                }
            }
            if nets.len() > 1 {
                let mut terminals: Vec<String> =
                    nets.values().flatten().map(|t| (*t).to_string()).collect();
                terminals.sort();
                out.push(Mismatch {
                    kind: MismatchKind::Short,
                    text: format!(
                        "{} share one conductor but belong to {} intended nets",
                        terminals.join(", "),
                        nets.len()
                    ),
                    terminals,
                    verified_by_continuity: self.verified_by_continuity,
                });
            }
            for terminal in stranded {
                out.push(Mismatch {
                    kind: MismatchKind::Stranded,
                    terminals: vec![terminal.to_string()],
                    verified_by_continuity: self.verified_by_continuity,
                    text: format!("{terminal} is on the prototype only; the sheet has no such net"),
                });
            }
        }
        let realized: BTreeMap<&str, usize> = wired
            .iter()
            .enumerate()
            .flat_map(|(index, group)| group.iter().map(move |t| (t.as_str(), index)))
            .collect();
        for group in drawn {
            let mut conductors: BTreeMap<Option<usize>, Vec<&str>> = BTreeMap::new();
            for terminal in group {
                conductors
                    .entry(realized.get(terminal.as_str()).copied())
                    .or_default()
                    .push(terminal.as_str());
            }
            if conductors.len() > 1 {
                let mut terminals: Vec<String> = group.iter().cloned().collect();
                terminals.sort();
                out.push(Mismatch {
                    kind: MismatchKind::Open,
                    text: format!(
                        "{} are one intended net but sit on {} conductors",
                        terminals.join(", "),
                        conductors.len()
                    ),
                    terminals,
                    verified_by_continuity: self.verified_by_continuity,
                });
            }
        }
        out
    }
}

/// How an instrument observes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Loading {
    /// Ideal observation: no current taken, nothing added to the circuit.
    Ideal,
    /// A stated input resistance, ohms. This is a real element of the circuit.
    Input { ohms: f64 },
}

impl Loading {
    /// The input resistance, when there is one.
    pub fn ohms(self) -> Option<f64> {
        match self {
            Loading::Ideal => None,
            Loading::Input { ohms } => Some(ohms),
        }
    }
}

/// One scope channel: where it sits and how it observes.
#[derive(Clone, Debug, PartialEq)]
pub struct Channel {
    pub name: String,
    pub plus: String,
    pub minus: String,
    pub loading: Loading,
}

/// A virtual instrument on the bench.
#[derive(Clone, Debug, PartialEq)]
pub enum Instrument {
    /// Two leads on actual contacts, reading across them.
    Meter {
        plus: String,
        minus: String,
        loading: Loading,
    },
    /// Channels over a time window in nanoseconds.
    Scope {
        channels: Vec<Channel>,
        window_ns: (u64, u64),
    },
    /// A virtual supply with its reference, open-circuit voltage, series resistance and the
    /// current at which it warns. A warning threshold is not a modelled current limit.
    Supply {
        plus: String,
        minus: String,
        volts: f64,
        series_ohms: f64,
        warn_above_a: Option<f64>,
    },
}

/// What an instrument keeps in the circuit when its display is closed.
#[derive(Clone, Debug, PartialEq)]
pub struct Retained {
    /// The contacts that stay visibly connected.
    pub connections: Vec<String>,
    /// The load that stays part of the topology, if any.
    pub load: Option<lince_network_solver::Element>,
}

/// A probe whose contact is gone.
#[derive(Clone, Debug, PartialEq)]
pub struct Unbound {
    pub instrument: String,
    pub terminal: String,
    pub reason: String,
}

impl Instrument {
    /// The contacts it is attached to.
    pub fn terminals(&self) -> Vec<&str> {
        match self {
            Instrument::Meter { plus, minus, .. } | Instrument::Supply { plus, minus, .. } => {
                vec![plus.as_str(), minus.as_str()]
            }
            Instrument::Scope { channels, .. } => channels
                .iter()
                .flat_map(|c| [c.plus.as_str(), c.minus.as_str()])
                .collect(),
        }
    }

    /// How it is said on a trace.
    pub fn name(&self) -> &'static str {
        match self {
            Instrument::Meter { .. } => "meter",
            Instrument::Scope { .. } => "scope",
            Instrument::Supply { .. } => "supply",
        }
    }

    /// The one element this instrument adds to the circuit, with **relative** nodes: node 0 is
    /// its first contact and node 1 its second. [`Compiled::attach`] renumbers them onto the
    /// group's nodes, and it refuses a second attachment of the same pair, so a loaded meter
    /// changes the circuit once however many displays show it.
    ///
    /// An ideal meter and an ideal scope channel add nothing and answer `None`. A supply is
    /// always an element: it is a source, not an observation.
    pub fn loads(&self) -> Option<lince_network_solver::Element> {
        match self {
            Instrument::Meter { loading, .. } => {
                loading.ohms().map(|ohms| lince_network_solver::Element {
                    id: 0,
                    a: 0,
                    b: 1,
                    model: lince_network_solver::Model::Resistor { ohms },
                })
            }
            Instrument::Scope { channels, .. } => channels
                .iter()
                .find_map(|c| c.loading.ohms())
                .map(|ohms| lince_network_solver::Element {
                    id: 0,
                    a: 0,
                    b: 1,
                    model: lince_network_solver::Model::Resistor { ohms },
                }),
            Instrument::Supply { volts, .. } => Some(lince_network_solver::Element {
                id: 0,
                a: 0,
                b: 1,
                model: lince_network_solver::Model::Voltage { volts: *volts },
            }),
        }
    }

    /// A supply's series resistance as its own element, between its internal node 1 and its
    /// positive contact.
    ///
    /// It is a second element, not folded into [`Instrument::loads`]: one resistance per modelled
    /// segment is what the solver is given, and an ideal source shorted by a jumper has to be
    /// refusable on its own terms. A source with no series resistance answers `None`, and so does
    /// every instrument that is not a supply.
    pub fn series(&self) -> Option<lince_network_solver::Element> {
        match self {
            Instrument::Supply { series_ohms, .. } if *series_ohms > 0.0 => {
                Some(lince_network_solver::Element {
                    id: 1,
                    a: 1,
                    b: 2,
                    model: lince_network_solver::Model::Resistor { ohms: *series_ohms },
                })
            }
            _ => None,
        }
    }

    /// The current at which the supply warns, when it states one. **A warning threshold is not a
    /// modelled current limit**: nothing here changes conduction, and a breach is reported as a
    /// rating breach, never as a prediction of physical damage.
    pub fn warn_above_a(&self) -> Option<f64> {
        match self {
            Instrument::Supply { warn_above_a, .. } => *warn_above_a,
            _ => None,
        }
    }

    /// What stays in the circuit when the display is closed.
    ///
    /// **The rule.** Closing a display is not disconnecting. The instrument keeps its visible
    /// connections and its electrical load until the builder disconnects it; only disconnecting
    /// changes the topology.
    pub fn retained_when_closed(&self) -> Retained {
        Retained {
            connections: self.terminals().iter().map(|t| (*t).to_string()).collect(),
            load: self.loads(),
        }
    }

    /// The probes whose contact is no longer in `present`.
    ///
    /// A vanished terminal marks its probe **unbound** until the builder reconnects it. It is
    /// never silently dropped and never moved to a neighbouring contact.
    pub fn unbound(&self, present: &BTreeSet<String>) -> Vec<Unbound> {
        self.terminals()
            .into_iter()
            .filter(|t| !present.contains(*t))
            .map(|terminal| Unbound {
                instrument: self.name().to_string(),
                terminal: terminal.to_string(),
                reason: "that contact is not on the board any more; reconnect the probe"
                    .to_string(),
            })
            .collect()
    }
}

/// The SI prefixes the Lince value field reads. Case matters: `M` is mega, `m` is milli.
/// Each prefix as its **decimal exponent**, not as a factor.
///
/// An SI prefix is an exact power of ten, and saying so lets the written value be parsed once, in
/// decimal, instead of being multiplied by a rounded factor afterwards: `10 µF` read as `10e-6`
/// is the double nearest 1e-5, while `10.0 * 1e-6` is one unit below it. The scaling must not
/// move a value the builder typed exactly.
const SI_PREFIXES: [(char, i32); 11] = [
    ('T', 12),
    ('G', 9),
    ('M', 6),
    ('k', 3),
    ('K', 3),
    ('m', -3),
    ('u', -6),
    ('µ', -6),
    ('n', -9),
    ('p', -12),
    ('f', -15),
];

/// The units the Lince value field reads, longest spelling first.
const UNITS: [(&str, &str); 13] = [
    ("ohm", "Ω"),
    ("Ohm", "Ω"),
    ("Hz", "Hz"),
    ("Ω", "Ω"),
    ("V", "V"),
    ("A", "A"),
    ("F", "F"),
    ("H", "H"),
    ("W", "W"),
    ("J", "J"),
    ("C", "C"),
    ("K", "K"),
    ("s", "s"),
];

/// Read a decimal with an additional power of ten in one rounding, shared by
/// typed quantities and the KiCad sheet value field. The text can itself
/// include an exponent, as in `2.2e-3 kΩ`.
pub fn scaled_decimal(text: &str, scale: i32) -> Option<f64> {
    let value = if scale == 0 {
        text.parse::<f64>().ok()?
    } else {
        let (digits, power) = match text.split_once(['e', 'E']) {
            None => (text, scale),
            Some((digits, exponent)) => (digits, exponent.parse::<i32>().ok()?.checked_add(scale)?),
        };
        format!("{digits}e{power}").parse::<f64>().ok()?
    };
    value.is_finite().then_some(value)
}

/// Parse a typed value as the Lince value field reads it: a number, an optional SI prefix and a
/// unit. **`1 MΩ` is one megohm.**
///
/// The prefix is case-sensitive SI: `M` mega, `m` milli, `k` and `K` kilo, `u` and `µ` micro.
/// Whitespace between the number, prefix and unit is optional.
pub fn parse_quantity(text: &str) -> Result<Quantity, Error> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err(Error::Refused("a value needs a number".to_string()));
    }
    let digits: String = trimmed
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '.' || *c == '-' || *c == '+' || matches!(c, 'e' | 'E'))
        .collect();
    // Checked for shape here; the exponent is folded in before it is parsed for real below.
    if digits.parse::<f64>().is_err() {
        return Err(Error::Refused(format!(
            "{trimmed}: expected a number, a prefix and a unit"
        )));
    }
    let rest = trimmed[digits.len()..].trim();
    let (unit, canonical) = UNITS
        .iter()
        .find(|(spelling, _)| rest.ends_with(spelling))
        .ok_or_else(|| {
            Error::Refused(format!(
                "{trimmed}: a typed value needs an explicit unit (Ω, V, A, F, H, s, Hz, W)"
            ))
        })?;
    let prefix = rest[..rest.len() - unit.len()].trim();
    let exponent = match prefix.chars().next() {
        None => 0,
        Some(symbol) if prefix.chars().count() == 1 => SI_PREFIXES
            .iter()
            .find(|(p, _)| *p == symbol)
            .map(|(_, exponent)| *exponent)
            .ok_or_else(|| Error::Refused(format!("{trimmed}: {symbol} is not an SI prefix")))?,
        Some(_) => {
            return Err(Error::Refused(format!(
                "{trimmed}: expected one SI prefix before {unit}"
            )));
        }
    };
    // One decimal parse of the whole written value, prefix included, so the result is the double
    // nearest what the builder typed rather than that value multiplied by a rounded factor.
    let scaled = scaled_decimal(&digits, exponent)
        .ok_or_else(|| Error::Refused(format!("{trimmed}: value out of range")))?;
    Ok(Quantity {
        value: scaled,
        unit: (*canonical).to_string(),
        text: trimmed.to_string(),
    })
}

/// The scale suffixes the `spice-passive/1` dialect reads, longest first, case-insensitive.
/// This is the table `lince_mixed_signal::dialect` already uses.
const SPICE_SUFFIXES: [(&str, f64); 9] = [
    ("meg", 1e6),
    ("t", 1e12),
    ("g", 1e9),
    ("k", 1e3),
    ("m", 1e-3),
    ("u", 1e-6),
    ("n", 1e-9),
    ("p", 1e-12),
    ("f", 1e-15),
];

/// Parse a passive value as the existing SPICE reader does: a number and a case-insensitive
/// scale suffix. **`1M` is one milliohm**, because SPICE spells mega `Meg`.
///
/// The dialect's values are bare numbers whose unit comes from the element letter, so the
/// returned unit is empty and the caller stamps it. Use [`parse_quantity`] for a typed Lince
/// value and [`import_preview`] to show the two readings together.
pub fn spice_passive_quantity(text: &str) -> Result<Quantity, Error> {
    let trimmed = text.trim();
    let lower = trimmed.to_ascii_lowercase();
    let (number, scale) = SPICE_SUFFIXES
        .iter()
        .find_map(|(suffix, scale)| lower.strip_suffix(suffix).map(|v| (v, *scale)))
        .unwrap_or((lower.as_str(), 1.0));
    let value: f64 = number
        .parse()
        .map_err(|_| Error::Refused(format!("{trimmed}: not a passive SPICE value")))?;
    let scaled = value * scale;
    if !(scaled.is_finite() && scaled > 0.0 && (1.0 / scaled).is_finite()) {
        return Err(Error::Refused(format!(
            "{trimmed}: a passive value is finite and positive"
        )));
    }
    Ok(Quantity {
        value: scaled,
        unit: String::new(),
        text: trimmed.to_string(),
    })
}

/// Both readings of the same text, for the import preview. The Lince reading comes first; a
/// reading the other dialect cannot make is left out, and when the two agree only one is shown.
pub fn import_preview(text: &str, unit: &str) -> Vec<Quantity> {
    let mut out = Vec::new();
    if let Ok(lince) = parse_quantity(&format!("{}{unit}", text.trim())) {
        out.push(lince);
    }
    if let Ok(spice) = spice_passive_quantity(text) {
        let shown = Quantity {
            value: spice.value,
            unit: unit.to_string(),
            text: format!("{} (spice-passive/1)", spice.text),
        };
        if out.first().map(|q| q.value) != Some(shown.value) {
            out.push(shown);
        }
    }
    out
}

/// Which end of a jumper a reconnect moves. Mirrors [`lince_ecad::prototype::Tip`], which
/// carries no `PartialEq` of its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tip {
    Start,
    End,
}

impl Tip {
    /// The ECAD tip this one is.
    pub fn to_ecad(self) -> lince_ecad::prototype::Tip {
        match self {
            Tip::Start => lince_ecad::prototype::Tip::Start,
            Tip::End => lince_ecad::prototype::Tip::End,
        }
    }
}

/// The sheet occurrence a seat or a staged placement names, by an identity that adding,
/// removing or renaming a symbol never shifts. The ECAD projection numbers its instances by
/// position, so a stored or batched command never carries that number: the writer resolves this
/// against the projection the sources give at the point of the batch it is in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Occurrence {
    /// The UUID of one of its symbols (any unit): what a new or renamed symbol never changes.
    Symbol(String),
    /// One copy of a reusable sheet. Symbols within copies share their UUID.
    At { sheet_path: String, symbol: String },
    /// Its reference, accepted only where exactly one occurrence of the sheet carries it.
    Reference(String),
}

impl Occurrence {
    /// The projected instance this occurrence is, or why it names none or more than one.
    pub fn resolve(
        &self,
        projection: &lince_ecad::kicad::circuit::Projection,
    ) -> Result<lince_ecad::Id, Error> {
        let matching = |keep: &dyn Fn(&lince_ecad::kicad::circuit::SheetOccurrence) -> bool| {
            projection
                .occurrences
                .iter()
                .filter(|(_, o)| keep(o))
                .map(|(&id, _)| id)
                .collect::<Vec<_>>()
        };
        let found = match self {
            Occurrence::At { sheet_path, symbol } => {
                matching(&|o| &o.sheet_path == sheet_path && o.symbols.contains(symbol))
            }
            Occurrence::Symbol(uuid) => matching(&|o| o.symbols.contains(uuid)),
            Occurrence::Reference(reference) => matching(&|o| &o.reference == reference),
        };
        match found.as_slice() {
            [one] => Ok(*one),
            [] => Err(Error::Refused(format!("the sheet holds no occurrence of {self}"))),
            _ => Err(Error::Refused(format!(
                "{self} names {} occurrences of the sheet: give its sheet path and symbol UUID",
                found.len()
            ))),
        }
    }
}

impl std::fmt::Display for Occurrence {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Occurrence::At { sheet_path, symbol } => write!(f, "symbol {symbol} on {sheet_path}"),
            Occurrence::Symbol(uuid) => write!(f, "symbol {uuid}"),
            Occurrence::Reference(reference) => write!(f, "{reference}"),
        }
    }
}

/// `occurrence` posed with its pin `anchor_pin` in `anchor_hole`, turned `quarter_turns`: the
/// projected instance and the ECAD seat.
fn pose_of(
    projection: &lince_ecad::kicad::circuit::Projection,
    occurrence: &Occurrence,
    anchor_pin: &str,
    anchor_hole: &str,
    quarter_turns: u8,
) -> Result<(lince_ecad::Id, lince_ecad::prototype::Seat), Error> {
    let instance = occurrence.resolve(projection)?;
    let design = projection.document.design();
    let part = design
        .instances
        .get(&instance)
        .and_then(|placed| design.parts.get(&placed.part))
        .ok_or_else(|| Error::Refused(format!("{occurrence} has no projected part")))?;
    let anchor_terminal = part
        .terminals
        .iter()
        .find(|(_, t)| t.pin == anchor_pin)
        .map(|(&id, _)| id)
        .ok_or_else(|| Error::Refused(format!("{occurrence} has no pin {anchor_pin}")))?;
    Ok((
        instance,
        lince_ecad::prototype::Seat {
            anchor_terminal,
            anchor_hole: anchor_hole.to_owned(),
            quarter_turns,
        },
    ))
}

/// What an editor can change about a bench build.
///
/// The geometry variants mirror [`lince_ecad::prototype::Command`] and convert to it with
/// [`Command::to_prototype`], so every seat, jumper and bridge still goes through that crate's
/// guarded `preview`/`accept`/`undo` path. They are mirrored rather than wrapped because this
/// enum is compared and journalled as a value and the ECAD command is not `PartialEq`.
#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    /// Seat a part, anchoring its pin `anchor_pin` in a hole.
    Seat {
        occurrence: Occurrence,
        anchor_pin: String,
        anchor_hole: String,
        quarter_turns: u8,
    },
    /// Lift a seated part off the board.
    Unseat { occurrence: Occurrence },
    /// Stage a placement without accepting it: previewed by [`stage`], never written.
    Provisional {
        occurrence: Occurrence,
        anchor_pin: String,
        anchor_hole: String,
        quarter_turns: u8,
    },
    /// Escape: the staged placement goes entirely ([`Placement::cancel`]). Never written.
    Cancel { occurrence: Occurrence },
    /// Attach a jumper between two holes.
    Attach {
        id: lince_ecad::Id,
        ends: [String; 2],
        bends: Vec<[i64; 2]>,
        rgb: [u8; 3],
    },
    /// Remove a jumper.
    Detach { id: lince_ecad::Id },
    /// Move one end of a jumper to another hole.
    Reconnect {
        id: lince_ecad::Id,
        tip: Tip,
        hole: String,
    },
    /// Change a jumper's bends and colour. Appearance only.
    Reshape {
        id: lince_ecad::Id,
        bends: Vec<[i64; 2]>,
        rgb: [u8; 3],
    },
    /// Make or break a solder bridge between two holes.
    Solder { ends: [String; 2], connected: bool },
    /// Occupy a socket with a part's pin, in the contact table.
    Occupy {
        part: String,
        pin: String,
        socket: String,
    },
    /// Free the socket a part's pin occupies.
    Vacate { part: String, pin: String },
    /// Define a hole in the project's own layout.
    DefineHole {
        name: String,
        group: String,
        at: [i64; 2],
        surface: Surface,
    },
    /// Declare a jumper identity, its bends and its colour.
    DefineJumper { id: u64, jumper: JumperDoc },
}

impl Command {
    /// The ECAD prototype command this one is over `projection`, for the variants that change
    /// geometry: an occurrence is resolved to the instance the projection numbers it by. The
    /// contact-table and layout-document variants answer `None`: they are the project's own
    /// sources, written through [`Contacts`] and [`LayoutDoc`].
    pub fn to_prototype(
        &self,
        projection: &lince_ecad::kicad::circuit::Projection,
    ) -> Result<Option<lince_ecad::prototype::Command>, Error> {
        use lince_ecad::prototype as p;
        Ok(Some(match self {
            Command::Seat {
                occurrence,
                anchor_pin,
                anchor_hole,
                quarter_turns,
            } => {
                let (instance, pose) =
                    pose_of(projection, occurrence, anchor_pin, anchor_hole, *quarter_turns)?;
                p::Command::Seat { instance, pose }
            }
            Command::Provisional {
                occurrence,
                anchor_pin,
                anchor_hole,
                quarter_turns,
            } => {
                let (instance, pose) =
                    pose_of(projection, occurrence, anchor_pin, anchor_hole, *quarter_turns)?;
                p::Command::Provisional { instance, pose }
            }
            Command::Unseat { occurrence } => p::Command::Unseat {
                instance: occurrence.resolve(projection)?,
            },
            Command::Cancel { occurrence } => p::Command::Cancel {
                instance: occurrence.resolve(projection)?,
            },
            Command::Attach {
                id,
                ends,
                bends,
                rgb,
            } => p::Command::Attach {
                id: *id,
                wire: p::Jumper {
                    ends: ends.clone(),
                    bends: bends.clone(),
                    rgb: *rgb,
                },
            },
            Command::Detach { id } => p::Command::Detach { id: *id },
            Command::Reconnect { id, tip, hole } => p::Command::Reconnect {
                id: *id,
                tip: tip.to_ecad(),
                hole: hole.clone(),
            },
            Command::Reshape { id, bends, rgb } => p::Command::Reshape {
                id: *id,
                bends: bends.clone(),
                rgb: *rgb,
            },
            Command::Solder { ends, connected } => p::Command::Solder {
                ends: ends.clone(),
                connected: *connected,
            },
            Command::Occupy { .. }
            | Command::Vacate { .. }
            | Command::DefineHole { .. }
            | Command::DefineJumper { .. } => return Ok(None),
        }))
    }

    /// The guarded Seat that accepts a staged placement as it was staged; `None` for any other
    /// command.
    pub fn accepting(&self) -> Option<Command> {
        match self {
            Command::Provisional {
                occurrence,
                anchor_pin,
                anchor_hole,
                quarter_turns,
            } => Some(Command::Seat {
                occurrence: occurrence.clone(),
                anchor_pin: anchor_pin.clone(),
                anchor_hole: anchor_hole.clone(),
                quarter_turns: *quarter_turns,
            }),
            _ => None,
        }
    }
}

/// `bench/layout.json` and `bench/contacts.csv`, the paths this discipline's writer owns.
pub const LAYOUT_PATH: &str = "bench/layout.json";
/// See [`LAYOUT_PATH`].
pub const CONTACTS_PATH: &str = "bench/contacts.csv";
/// The hole spacing a layout starts with when the project carries none: 0.1 in.
pub const DEFAULT_PITCH_NM: i64 = 2_540_000;

/// The bench discipline's writer, for [`crate::session::Session::install_writer`]: every
/// [`crate::session::Edit::Bench`] command that changes the project's own bench sources, written
/// through [`Contacts`] and [`LayoutDoc`].
///
/// **Seat, Attach, Reconnect, Reshape and Solder run through the ECAD prototype.** Each derives
/// the [`lince_ecad::prototype::Prototype`] the two bench files state over the project's sheet
/// ([`derive_prototype`]), accepts the command on it with `Prototype::accept`, which is the guard
/// (an occupied hole, a lead with no hole under it, a bridge between lands that are not adjacent
/// perfboard, an unknown jumper), and writes what changed back to `bench/contacts.csv` and
/// `bench/layout.json` in the same edit. A refusal by the prototype, or by the contact table (a
/// hole a row the prototype cannot seat still holds), writes nothing. The commands of one batch
/// apply in order, each over what the ones before it left. Unseat and Detach are refused by name:
/// Vacate frees a part's or a jumper's rows.
///
/// A layout an earlier build seeded with no holes is replaced by a typed one.
pub fn writer(
    edit: &crate::session::Edit,
    staged: &BTreeMap<String, crate::session::Staged>,
) -> Result<BTreeMap<String, Vec<u8>>, Error> {
    use crate::session::Edit;
    fn collect<'a>(edit: &'a Edit, out: &mut Vec<&'a Command>) {
        match edit {
            Edit::Bench(command) => out.push(command),
            Edit::Batch(each) => {
                for one in each {
                    collect(one, out);
                }
            }
            _ => {}
        }
    }
    let mut commands = Vec::new();
    collect(edit, &mut commands);
    if commands.is_empty() {
        return Ok(BTreeMap::new());
    }
    let mut layout = match staged.get(LAYOUT_PATH) {
        Some(one)
            if serde_json::from_slice::<serde_json::Value>(&one.bytes)
                .ok()
                .and_then(|value| value.get("schema").cloned())
                == Some(serde_json::Value::from(LAYOUT_SCHEMA)) =>
        {
            LayoutDoc::read(&one.bytes)?
        }
        _ => LayoutDoc::new("bench board", DEFAULT_PITCH_NM),
    };
    let mut contacts = match staged.get(CONTACTS_PATH) {
        Some(one) if one.bytes.iter().filter(|b| **b == b'\n').count() > 1 => {
            Contacts::read(&one.bytes)?
        }
        _ => Contacts::new(),
    };
    let (mut layout_changed, mut contacts_changed) = (false, false);
    // The sheet's projection, read once and only when a command needs the prototype.
    let mut projection: Option<lince_ecad::kicad::circuit::Projection> = None;
    for command in commands {
        match command {
            Command::Occupy { part, pin, socket } => {
                contacts.occupy(part, pin, socket)?;
                contacts_changed = true;
            }
            Command::Vacate { part, pin } => {
                contacts.vacate(part, pin)?;
                contacts_changed = true;
            }
            Command::DefineHole {
                name,
                group,
                at,
                surface,
            } => {
                layout.define_hole(name, group, *at, *surface)?;
                layout_changed = true;
            }
            Command::DefineJumper { id, jumper } => {
                layout.define_jumper(*id, jumper.clone())?;
                layout_changed = true;
            }
            Command::Seat { .. }
            | Command::Attach { .. }
            | Command::Reconnect { .. }
            | Command::Reshape { .. }
            | Command::Solder { .. } => {
                let projected = match projection.take() {
                    Some(one) => one,
                    None => project_sheet(staged)?,
                };
                accept(&projected, &mut layout, &mut contacts, command)?;
                projection = Some(projected);
                layout_changed = true;
                contacts_changed = true;
            }
            Command::Provisional { .. } | Command::Cancel { .. } => {
                return Err(Error::Unsupported {
                    what: format!("{command:?}"),
                    reason: "a staged placement is previewed (bench::stage) and cancelled on the \
                             prototype, never written; Seat accepts it"
                        .to_owned(),
                });
            }
            Command::Unseat { .. } | Command::Detach { .. } => {
                return Err(Error::Unsupported {
                    what: format!("{command:?}"),
                    reason: "lifting a part or removing a jumper is not written by the bench \
                             writer; Vacate frees its contact rows"
                        .to_owned(),
                });
            }
        }
    }
    let mut out = BTreeMap::new();
    if layout_changed {
        out.insert(LAYOUT_PATH.to_owned(), layout.write()?);
    }
    if contacts_changed {
        out.insert(
            CONTACTS_PATH.to_owned(),
            contacts.write(&|object| object.key.to_string()),
        );
    }
    Ok(out)
}

/// The projected document's identity in the bench writer. It is never saved.
const PROJECTED: lince_ecad::Id = 1;

/// The project's KiCad sheet, projected as the ECAD document a prototype is built over.
fn project_sheet(
    staged: &BTreeMap<String, crate::session::Staged>,
) -> Result<lince_ecad::kicad::circuit::Projection, Error> {
    let prefix = crate::objects::directory(crate::objects::Discipline::Electronics);
    let files: BTreeMap<String, Vec<u8>> = staged
        .iter()
        .filter_map(|(path, one)| {
            path.strip_prefix(prefix)
                .map(|name| (name.to_owned(), one.bytes.clone()))
        })
        .collect();
    let refuse = |why: String| Error::Unsupported {
        what: "a bench seat, jumper or bridge".to_owned(),
        reason: format!("it is checked against the project's sheet, which {why}"),
    };
    if !files.keys().any(|name| name.ends_with(".kicad_sch")) {
        return Err(refuse("this project does not have yet".to_owned()));
    }
    let sheet = lince_ecad::kicad::circuit::ProjectSheet::read(&files)
        .map_err(|why| refuse(format!("does not read: {why}")))?;
    sheet
        .project(&files, PROJECTED)
        .map_err(|why| refuse(format!("does not project: {why}")))
}

/// The jumpers the bench states: each declared jumper whose ends the contact table holds. A
/// declared jumper with no row is not attached yet; one with one end or three is refused, naming
/// it.
fn attached_jumpers(
    layout: &LayoutDoc,
    contacts: &Contacts,
) -> Result<BTreeMap<u64, lince_ecad::prototype::Jumper>, Error> {
    let mut out = BTreeMap::new();
    for (&id, jumper) in &layout.jumpers {
        if contacts.rows.iter().all(|row| row.part != jumper.part) {
            continue;
        }
        out.insert(
            id,
            lince_ecad::prototype::Jumper {
                ends: contacts.ends_of(&jumper.part)?,
                bends: jumper.bends.clone(),
                rgb: jumper.rgb,
            },
        );
    }
    Ok(out)
}

/// The [`lince_ecad::prototype::Prototype`] the two bench files state over `projection`: the
/// layout's holes, every attached jumper, every kept solder bridge, and every part whose leads
/// sit as one rigid seat (an anchor lead in its hole and the rest where the footprint puts them,
/// in one of four quarter turns). A part whose leads are bent to other holes, or not all in the
/// contact table, is not seated and is named in the second value: its rows stay the contact
/// table's, and a hole they hold is still refused to anything else when a result is written.
pub fn derive_prototype(
    projection: &lince_ecad::kicad::circuit::Projection,
    layout: &LayoutDoc,
    contacts: &Contacts,
) -> Result<(lince_ecad::prototype::Prototype, Vec<String>), Error> {
    use lince_ecad::prototype::{Command as P, Layout, Prototype, Seat};
    let refuse = |why: String| Error::Refused(format!("the bench does not hold together: {why}"));
    let document = &projection.document;
    let holes = Layout::from_groups(layout.to_holes(), layout.pitch_nm).map_err(refuse)?;
    let mut built = Prototype::on(PROJECTED, document, holes);
    for (id, wire) in attached_jumpers(layout, contacts)? {
        let revision = built.revision();
        built
            .accept(document, revision, &P::Attach { id, wire })
            .map_err(|why| refuse(format!("jumper {id}: {why}")))?;
    }
    for ends in &layout.bridges {
        let revision = built.revision();
        let solder = P::Solder {
            ends: ends.clone(),
            connected: true,
        };
        built
            .accept(document, revision, &solder)
            .map_err(|why| refuse(format!("bridge {} to {}: {why}", ends[0], ends[1])))?;
    }
    let mut bent = Vec::new();
    for (&instance, placed) in &document.design().instances {
        let Some(part) = document.design().parts.get(&placed.part) else {
            continue;
        };
        let wanted: BTreeMap<lince_ecad::Id, &str> = part
            .terminals
            .iter()
            .filter_map(|(&terminal, t)| {
                contacts
                    .socket_of(&placed.label, &t.pin)
                    .map(|socket| (terminal, socket))
            })
            .collect();
        let Some((&anchor, &hole)) = wanted.iter().next() else {
            continue;
        };
        let mut seated = false;
        for quarter_turns in 0..4 {
            let mut trial = built.clone();
            let pose = Seat {
                anchor_terminal: anchor,
                anchor_hole: hole.to_owned(),
                quarter_turns,
            };
            let revision = trial.revision();
            if trial
                .accept(document, revision, &P::Seat { instance, pose })
                .is_err()
            {
                continue;
            }
            let Ok(topology) = trial.topology(document) else {
                continue;
            };
            let agrees = part.terminals.keys().all(|&terminal| {
                topology
                    .pin_hole
                    .get(&lince_ecad::Pin { instance, terminal })
                    .map(String::as_str)
                    == wanted.get(&terminal).copied()
            });
            if agrees {
                built = trial;
                seated = true;
                break;
            }
        }
        if !seated {
            bent.push(placed.label.clone());
        }
    }
    Ok((built, bent))
}

/// A placement staged on the bench's prototype and not accepted ([`Command::Provisional`]): the
/// prototype holding it, which its topology does not see, and the preview of accepting it.
pub struct Placement {
    /// The staging command, by occurrence identity.
    pub command: Command,
    /// The projected instance it resolved to.
    pub instance: lince_ecad::Id,
    /// The bench's prototype with the placement staged.
    pub prototype: lince_ecad::prototype::Prototype,
    /// What accepting it would do: every lead's hole and every binding that changes.
    pub preview: lince_ecad::prototype::Preview,
}

impl Placement {
    /// Escape: the staged placement goes entirely ([`Command::Cancel`]); the prototype answered
    /// is the bench as it was before staging.
    pub fn cancel(
        mut self,
        projection: &lince_ecad::kicad::circuit::Projection,
    ) -> Result<lince_ecad::prototype::Prototype, Error> {
        let revision = self.prototype.revision();
        self.prototype
            .accept(
                &projection.document,
                revision,
                &lince_ecad::prototype::Command::Cancel {
                    instance: self.instance,
                },
            )
            .map_err(|why| Error::Refused(format!("the staged placement did not cancel: {why}")))?;
        Ok(self.prototype)
    }

    /// The guarded Seat that accepts it as staged.
    pub fn seat(&self) -> Option<Command> {
        self.command.accepting()
    }
}

/// Stage `command`, a [`Command::Provisional`], on the prototype the bench files state over
/// `projection`: the placement is held, not accepted, and previewed as the Seat that would accept
/// it. A placement the guard refuses (an occupied hole, a lead with no hole) is refused here,
/// before anything is written. Nothing is written either way.
pub fn stage(
    projection: &lince_ecad::kicad::circuit::Projection,
    layout: &LayoutDoc,
    contacts: &Contacts,
    command: &Command,
) -> Result<Placement, Error> {
    let Command::Provisional { occurrence, .. } = command else {
        return Err(Error::Refused(format!("{command:?} is not a staged placement")));
    };
    let instance = occurrence.resolve(projection)?;
    let (mut prototype, _) = derive_prototype(projection, layout, contacts)?;
    let document = &projection.document;
    let staging = command
        .to_prototype(projection)?
        .ok_or_else(|| Error::Refused("a staged placement is a prototype command".to_owned()))?;
    let revision = prototype.revision();
    prototype
        .accept(document, revision, &staging)
        .map_err(|why| Error::Refused(format!("{occurrence} cannot be staged: {why}")))?;
    let seat = command
        .accepting()
        .ok_or_else(|| Error::Refused("a staged placement has a seat".to_owned()))?
        .to_prototype(projection)?
        .ok_or_else(|| Error::Refused("a seat is a prototype command".to_owned()))?;
    let revision = prototype.revision();
    let preview = prototype
        .preview(document, revision, &seat)
        .map_err(|why| Error::Refused(format!("the bench refuses {occurrence} there: {why}")))?;
    Ok(Placement {
        command: command.clone(),
        instance,
        prototype,
        preview,
    })
}

/// `bench/contacts.csv` as a change set that renames sheet references must leave it, or `None`
/// when it renames no part the table seats (02, "Rename J1, save and reopen. Resolve the same
/// contact").
///
/// A row's part is a display label; its identity is the sheet pin its label resolves to before
/// the change, by symbol UUID ([`Contacts::resolve`]). Written back against the sheet after the
/// change ([`Contacts::write`]), a renamed symbol's rows carry its new reference and keep their
/// sockets, so J1 renamed J5 keeps A2. A row the sheet before the change cannot answer (a jumper,
/// a reference drawn at two sheet instances, a symbol the change deletes) keeps its label.
///
/// `staged` is the sources before the change set, `out` what it writes. Refused when a renamed
/// label would meet another row's label, so a lead never silently takes another part's socket.
pub fn follow_renames(
    staged: &BTreeMap<String, crate::session::Staged>,
    out: &BTreeMap<String, crate::session::Staged>,
) -> Result<Option<Vec<u8>>, Error> {
    let prefix = crate::objects::directory(crate::objects::Discipline::Electronics);
    if !out
        .keys()
        .any(|path| path.starts_with(prefix) && path.ends_with(".kicad_sch"))
    {
        return Ok(None);
    }
    let Some(table) = out.get(CONTACTS_PATH).or_else(|| staged.get(CONTACTS_PATH)) else {
        return Ok(None);
    };
    let mut contacts = Contacts::read(&table.bytes)?;
    let files = |overlay: Option<&BTreeMap<String, crate::session::Staged>>| {
        let mut files: BTreeMap<String, Vec<u8>> = BTreeMap::new();
        for source in std::iter::once(staged).chain(overlay) {
            for (path, one) in source {
                if let Some(name) = path.strip_prefix(prefix) {
                    files.insert(name.to_owned(), one.bytes.clone());
                }
            }
        }
        files
    };
    let parts = |files: &BTreeMap<String, Vec<u8>>| {
        lince_ecad::kicad::circuit::ProjectSheet::read(files).and_then(|sheet| sheet.parts())
    };
    // A sheet that does not read on either side names nothing to follow; its own readers say why.
    let (Ok(before), Ok(after_sheet)) = (
        parts(&files(None)),
        lince_ecad::kicad::circuit::ProjectSheet::read(&files(Some(out))),
    ) else {
        return Ok(None);
    };
    // Check before grouping symbols into parts, which would collapse two
    // instances of the same unit under the new reference. Distinct units
    // of a split symbol and distinct sheet placements remain independent.
    let mut units = BTreeMap::new();
    let seated: BTreeSet<_> = contacts.rows().iter().map(|row| row.part.as_str()).collect();
    let graph = after_sheet.graph();
    for pin in graph.groups.iter().flatten().chain(&graph.dangling).chain(&graph.open) {
        let Some(reference) = after_sheet.reference(pin) else { continue };
        if !seated.contains(reference.as_str()) { continue }
        let Some(symbol) = after_sheet.at(&pin.path).and_then(|s| s.symbol_by_uuid(&pin.symbol))
        else { continue };
        let key = (&pin.path, reference.clone(), symbol.unit);
        if units.insert(key, &pin.symbol).is_some_and(|id| id != &pin.symbol) {
            return Err(Error::Refused(format!(
                "the renamed references would meet at {reference} in {CONTACTS_PATH}, so nothing was renamed"
            )));
        }
    }
    let Ok(after) = after_sheet.parts() else { return Ok(None) };
    let project = crate::ProjectId("bench-contacts".to_owned());
    contacts.resolve(&|part, pin| {
        let mut drawn = before.iter().filter(|p| p.reference == part);
        let (Some(one), None) = (drawn.next(), drawn.next()) else {
            return None;
        };
        let id = one.pins.get(pin)?;
        Some(ObjectRef {
            project: project.clone(),
            occurrence: Vec::new(),
            discipline: crate::objects::Discipline::Electronics,
            key: ObjectKey::SheetPin {
                sheet_path: id.path.clone(),
                symbol: id.symbol.clone(),
                pin: id.number.clone(),
            },
        })
    });
    let reference_in = |parts: &[lince_ecad::kicad::circuit::SheetPart], object: &ObjectRef| {
        let ObjectKey::SheetPin {
            sheet_path, symbol, ..
        } = &object.key
        else {
            return None;
        };
        parts
            .iter()
            .find(|p| {
                p.pins
                    .values()
                    .any(|id| id.symbol == *symbol && id.path == *sheet_path)
            })
            .map(|p| p.reference.clone())
    };
    // Deleted by the change: the label it had.
    let names = |object: &ObjectRef| {
        reference_in(after.as_slice(), object)
            .or_else(|| reference_in(before.as_slice(), object))
            .unwrap_or_default()
    };
    let renamed = contacts.rows().iter().any(|row| {
        row.object
            .as_ref()
            .is_some_and(|object| names(object) != row.part)
    });
    if !renamed {
        return Ok(None);
    }
    let bytes = contacts.write(&names);
    Contacts::read(&bytes).map_err(|why| {
        Error::Refused(format!(
            "the renamed references would meet in {CONTACTS_PATH}, so nothing was renamed: {why}"
        ))
    })?;
    Ok(Some(bytes))
}

/// The project's sheet as the KiCad change set `kicad` would leave it, projected: what a part
/// staged together with its new symbol is staged over. Nothing is written.
pub fn project_with(
    staged: &BTreeMap<String, crate::session::Staged>,
    kicad: &[lince_ecad::kicad::edit::Edit],
) -> Result<lince_ecad::kicad::circuit::Projection, Error> {
    let prefix = crate::objects::directory(crate::objects::Discipline::Electronics);
    let mut files: BTreeMap<String, Vec<u8>> = staged
        .iter()
        .filter_map(|(path, one)| {
            path.strip_prefix(prefix)
                .map(|name| (name.to_owned(), one.bytes.clone()))
        })
        .collect();
    if !kicad.is_empty() {
        let mut sources = BTreeMap::new();
        for (name, bytes) in &files {
            let kicad_source = [
                ".kicad_sch",
                ".kicad_pcb",
                ".kicad_sym",
                ".kicad_mod",
                "sym-lib-table",
                "fp-lib-table",
            ]
            .iter()
            .any(|end| name.ends_with(end));
            if kicad_source {
                let source = lince_ecad::kicad::sexpr::Source::parse(name, bytes).map_err(
                    |reason| Error::Unsupported {
                        what: format!("{prefix}{name}"),
                        reason,
                    },
                )?;
                sources.insert(name.clone(), source);
            }
        }
        let written = lince_ecad::kicad::edit::apply(&mut sources, kicad).map_err(|reason| {
            Error::Unsupported {
                what: "the KiCad change set".to_owned(),
                reason,
            }
        })?;
        files.extend(written.bytes);
    }
    let staged: BTreeMap<String, crate::session::Staged> = files
        .into_iter()
        .map(|(name, bytes)| {
            (
                format!("{prefix}{name}"),
                crate::session::Staged::new(bytes, lince_ailuros_package::manifest::Role::Source),
            )
        })
        .collect();
    project_sheet(&staged)
}

/// Accept one geometry command on the prototype the bench files state, then write what it
/// changed back to them: a seated part's contact rows, a jumper's end rows, bends and colour, a
/// bridge. A row keeps the sheet identity it was resolved to when only its hole moves.
fn accept(
    projection: &lince_ecad::kicad::circuit::Projection,
    layout: &mut LayoutDoc,
    contacts: &mut Contacts,
    command: &Command,
) -> Result<(), Error> {
    let (mut built, _) = derive_prototype(projection, layout, contacts)?;
    let document = &projection.document;
    let Some(ecad) = command.to_prototype(projection)? else {
        return Err(Error::Refused(format!("{command:?} is not a prototype command")));
    };
    let revision = built.revision();
    built
        .accept(document, revision, &ecad)
        .map_err(|why| Error::Refused(format!("the bench refuses {}: {why}", describe(command))))?;
    let declared = |id: &lince_ecad::Id| -> Result<String, Error> {
        layout
            .jumpers
            .get(id)
            .map(|jumper| jumper.part.clone())
            .ok_or_else(|| {
                Error::Refused(format!(
                    "jumper {id} is not declared in {LAYOUT_PATH}: declare it with the reference \
                     its contact rows use (DefineJumper) first"
                ))
            })
    };
    match command {
        Command::Seat { occurrence, .. } => {
            let instance = &occurrence.resolve(projection)?;
            let design = document.design();
            let placed = design
                .instances
                .get(instance)
                .ok_or_else(|| Error::Refused(format!("{occurrence} is not on the sheet")))?;
            let part = design
                .parts
                .get(&placed.part)
                .ok_or_else(|| Error::Refused(format!("{} has no part", placed.label)))?;
            let topology = built
                .topology(document)
                .map_err(|why| Error::Refused(format!("the bench refuses the seat: {why}")))?;
            // The part's rows leave together, so a turn may move one lead into another's hole.
            let mut kept: BTreeMap<String, Option<ObjectRef>> = BTreeMap::new();
            contacts.rows.retain(|row| {
                if row.part == placed.label {
                    kept.insert(row.pin.clone(), row.object.clone());
                    false
                } else {
                    true
                }
            });
            for (&terminal, t) in &part.terminals {
                let pin = lince_ecad::Pin {
                    instance: *instance,
                    terminal,
                };
                let Some(hole) = topology.pin_hole.get(&pin) else {
                    continue;
                };
                contacts.occupy(&placed.label, &t.pin, hole)?;
                if let Some(Some(object)) = kept.remove(&t.pin)
                    && let Some(row) = contacts.rows.last_mut()
                {
                    row.object = Some(object);
                }
            }
        }
        Command::Attach {
            id,
            ends,
            bends,
            rgb,
        } => {
            let part = declared(id)?;
            if contacts.rows.iter().any(|row| row.part == part) {
                return Err(Error::Refused(format!(
                    "{part} already has contact rows; Reconnect moves an end of it"
                )));
            }
            contacts.occupy(&part, "1", &ends[0])?;
            contacts.occupy(&part, "2", &ends[1])?;
            let jumper = layout
                .jumpers
                .get_mut(id)
                .ok_or_else(|| Error::Refused(format!("jumper {id} is not declared")))?;
            jumper.bends.clone_from(bends);
            jumper.rgb = *rgb;
        }
        Command::Reconnect { id, tip, hole } => {
            let part = declared(id)?;
            let mut pins: Vec<String> = contacts
                .rows
                .iter()
                .filter(|row| row.part == part)
                .map(|row| row.pin.clone())
                .collect();
            pins.sort();
            let pin = match tip {
                Tip::Start => pins.first(),
                Tip::End => pins.get(1),
            }
            .cloned()
            .ok_or_else(|| Error::Refused(format!("{part}: a jumper has two ends")))?;
            contacts.reconnect(&part, &pin, hole)?;
        }
        Command::Reshape { id, bends, rgb } => {
            let jumper = layout.jumpers.get_mut(id).ok_or_else(|| {
                Error::Refused(format!("jumper {id} is not declared in {LAYOUT_PATH}"))
            })?;
            jumper.bends.clone_from(bends);
            jumper.rgb = *rgb;
        }
        Command::Solder { ends, connected } => {
            let mut pair = ends.clone();
            pair.sort();
            if *connected {
                layout.bridges.insert(pair);
            } else {
                layout.bridges.remove(&pair);
            }
        }
        other => {
            return Err(Error::Refused(format!(
                "{other:?} is not written through the prototype"
            )));
        }
    }
    Ok(())
}

/// A command as a refusal names it.
fn describe(command: &Command) -> String {
    match command {
        Command::Seat {
            occurrence,
            anchor_pin,
            anchor_hole,
            ..
        } => format!("seating {occurrence} with pin {anchor_pin} at {anchor_hole}"),
        Command::Attach { id, ends, .. } => {
            format!("jumper {id} from {} to {}", ends[0], ends[1])
        }
        Command::Reconnect { id, hole, .. } => format!("moving jumper {id} to {hole}"),
        Command::Reshape { id, .. } => format!("reshaping jumper {id}"),
        Command::Solder { ends, connected } => format!(
            "{} the bridge {} to {}",
            if *connected { "soldering" } else { "removing" },
            ends[0],
            ends[1]
        ),
        other => format!("{other:?}"),
    }
}
