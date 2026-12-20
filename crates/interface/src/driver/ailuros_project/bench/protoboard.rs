//! The protoboard (Workbench, "Start with a blank bench"): the board **Add → Protoboard** offers,
//! a hole pattern, pitch and conductive groups of the builder's own, the holes joined to the one
//! under the pointer and a label on every break.
//!
//! **Add seeds an empty board; this group offers the board.** The project commands seed "an
//! empty, valid source for the selected editor" (Authoring), so `Add protoboard` stages a
//! `bench/layout.json` with no holes. This group then offers a split-rail breadboard
//! (`Use offered board`) beside the controls that define any other pattern (`Preview board`,
//! `Accept board`, `Define hole`, `Remove hole`, `Set pitch`). Every change is the whole new
//! layout as one guarded edit ([`Edit::Source`] through [`apply_edit`]), which Undo reverses. The
//! contact table is never touched, and a board that would lose a hole a lead or a jumper end sits
//! in is refused by name.
//!
//! **Colour is not connectivity.** `bench/layout.json` holds the board identity, the hole
//! positions and the conductive groups (Package) and no printed colour. What is revealed under the
//! pointer and every break come from the conductive groups alone, through
//! [`lince_ecad::prototype::Layout::group_members`] and [`lince_ecad::prototype::Layout::breaks`].
//! The offered board's top and bottom `+` rails, which a real board prints with one red stripe,
//! stay two conductors, and so do the two halves of a split rail under one continuous stripe.
//! The drawing shows the state of a hole by its shape as well as its tint: a hollow square is a
//! separate conductor, a filled circle is joined to the hole under the pointer, and a ringed
//! circle is that hole.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::Arc;

use lince_ailuros_project::bench::{Contacts, LayoutDoc, Surface};
use lince_ailuros_project::session::{Edit, Session};
use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::{NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{Dir, LayoutStyle, Sizing, Visual};
use lince_content::world::World;
use lince_controls::look;
use lince_ecad::prototype;

use super::parts::{Mark, Overlay};
use crate::driver::ailuros_project::{Castle, apply_edit, caption, group, value};

/// The board's own source and the contact table it is checked against.
const LAYOUT: &str = "bench/layout.json";
const CONTACTS: &str = "bench/contacts.csv";

/// The most numbered rows a defined board may have.
const MAX_ROWS: u32 = 200;
/// The most holes a defined board may have: what [`prototype::Layout::from_groups`] accepts, so
/// every board this editor writes is one the bench can use.
const MAX_HOLES: u64 = 4096;

/// How many screen pixels one pitch takes in the drawing, before a large board is scaled down.
const PX_PER_PITCH: f64 = 14.0;
/// The largest drawing, in logical pixels.
const MAX_W: f64 = 900.0;
const MAX_H: f64 = 560.0;
/// The space around the outermost holes of the drawing.
const MARGIN: f32 = 10.0;

/// The kinds of board a builder can define by its numbers. Any other pattern is defined hole by
/// hole with `Define hole`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    /// Strips across each numbered row on either side of a centre gap, with supply rails along
    /// the long edges.
    Breadboard,
    /// One copper strip per lettered line, running the length of the board.
    Stripboard,
    /// Isolated pads: every hole its own conductor.
    Perfboard,
}

impl Kind {
    fn parse(text: &str) -> Result<Kind, String> {
        match text.trim().to_ascii_lowercase().as_str() {
            "breadboard" => Ok(Kind::Breadboard),
            "stripboard" => Ok(Kind::Stripboard),
            "perfboard" => Ok(Kind::Perfboard),
            other => Err(format!(
                "Pattern: {other} is not breadboard, stripboard or perfboard; define any other \
                 pattern hole by hole with Define hole"
            )),
        }
    }

    fn name(self) -> &'static str {
        match self {
            Kind::Breadboard => "breadboard",
            Kind::Stripboard => "stripboard",
            Kind::Perfboard => "perfboard",
        }
    }
}

/// A board defined by its numbers.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Pattern {
    pub(crate) kind: Kind,
    /// The board identity the layout names.
    pub(crate) board: String,
    /// Numbered rows along the board: the length of a stripboard's strips, the columns of a
    /// perfboard.
    pub(crate) rows: u32,
    /// Lettered holes of each strip on either side of a breadboard's centre gap; a stripboard's
    /// strips; a perfboard's lines.
    pub(crate) strip: u32,
    /// The hole-to-hole spacing, nm.
    pub(crate) pitch_nm: i64,
    /// A breadboard's centre gap from the last strip hole of one side to the first of the other,
    /// nm. At least one pitch.
    pub(crate) gap_nm: i64,
    /// A breadboard's supply rails along each long edge: 0, 1 or 2.
    pub(crate) rails: u32,
    /// The row after which every rail is split into two conductors; 0 keeps each rail whole.
    pub(crate) split_after: u32,
}

/// One lettered line of a board, top to bottom.
#[derive(Clone, Copy)]
enum Line {
    /// A supply rail: on the top or bottom edge, `+` or `-`.
    Rail { top: bool, plus: bool },
    /// The `letter`-th strip line (A is 0).
    Strip { letter: u32 },
}

/// The letter of the `index`-th line, A first.
fn letter(index: u32) -> char {
    char::from(b'A' + u8::try_from(index).unwrap_or(25).min(25))
}

impl Pattern {
    /// The board `Add → Protoboard` offers: 30 numbered rows, strips A–E and F–J either side of a
    /// 7.62 mm (0.3 in) centre gap on a 2.54 mm pitch, and a `+` and a `-` supply rail along each
    /// long edge, every rail split between rows 15 and 16.
    pub(crate) fn offered(board: &str) -> Pattern {
        Pattern {
            kind: Kind::Breadboard,
            board: board.to_owned(),
            rows: 30,
            strip: 5,
            pitch_nm: 2_540_000,
            gap_nm: 7_620_000,
            rails: 2,
            split_after: 15,
        }
    }

    /// Every hole of the pattern: its name, its conductive group and where it is, nm. Refuses a
    /// pattern the bench could not use, saying which number is wrong.
    pub(crate) fn holes(&self) -> Result<Vec<(String, String, [i64; 2])>, String> {
        let pitch = self.pitch_nm;
        if !(1..=lince_ecad::MAX_COORD).contains(&pitch) {
            return Err("Pitch: a board needs a positive pitch under one metre".to_owned());
        }
        if !(1..=MAX_ROWS).contains(&self.rows) {
            return Err(format!("Rows: a board has 1 to {MAX_ROWS} numbered rows"));
        }
        let most = if self.kind == Kind::Breadboard {
            13
        } else {
            26
        };
        if !(1..=most).contains(&self.strip) {
            return Err(format!(
                "Strip holes: a {} has 1 to {most} lettered holes {}",
                self.kind.name(),
                if self.kind == Kind::Breadboard {
                    "on each side of its centre gap"
                } else {
                    "across it"
                }
            ));
        }
        let rows = u64::from(self.rows);
        let total = match self.kind {
            Kind::Breadboard => rows * (2 * u64::from(self.strip) + 2 * u64::from(self.rails)),
            Kind::Stripboard | Kind::Perfboard => rows * u64::from(self.strip),
        };
        if total > MAX_HOLES {
            return Err(format!(
                "this pattern has {total} holes; a protoboard has at most {MAX_HOLES}"
            ));
        }
        let x = |row: u32| i64::from(row - 1) * pitch;
        let mut out = Vec::new();
        match self.kind {
            Kind::Stripboard | Kind::Perfboard => {
                for line in 0..self.strip {
                    let y = i64::from(line) * pitch;
                    for row in 1..=self.rows {
                        let name = format!("{}{row}", letter(line));
                        let group = if self.kind == Kind::Stripboard {
                            format!("strip {}", letter(line))
                        } else {
                            format!("pad {name}")
                        };
                        out.push((name, group, [x(row), y]));
                    }
                }
            }
            Kind::Breadboard => {
                if self.rails > 2 {
                    return Err(
                        "Rails per side: a breadboard has 0, 1 or 2 rails along each \
                                long edge"
                            .to_owned(),
                    );
                }
                if self.gap_nm < pitch || self.gap_nm > lince_ecad::MAX_COORD {
                    return Err(
                        "Centre gap: at least one pitch from the last hole of one side to the \
                         first of the other"
                            .to_owned(),
                    );
                }
                if self.split_after != 0 && self.split_after >= self.rows {
                    return Err(format!(
                        "Split rails after row: 0 keeps each rail whole, or a row from 1 to {}",
                        self.rows - 1
                    ));
                }
                let mut lines: Vec<(Line, i64)> = Vec::new();
                let mut y = 0i64;
                let top: &[bool] = match self.rails {
                    0 => &[],
                    1 => &[true],
                    _ => &[false, true],
                };
                for &plus in top {
                    lines.push((Line::Rail { top: true, plus }, y));
                    y += pitch;
                }
                // One empty line between the rails and the strips.
                if self.rails > 0 {
                    y += pitch;
                }
                for letter in 0..self.strip {
                    lines.push((Line::Strip { letter }, y));
                    y += pitch;
                }
                // The centre gap, measured from the last hole of one side to the first of the
                // other.
                y += self.gap_nm - pitch;
                for letter in self.strip..2 * self.strip {
                    lines.push((Line::Strip { letter }, y));
                    y += pitch;
                }
                if self.rails > 0 {
                    y += pitch;
                }
                let bottom: &[bool] = match self.rails {
                    0 => &[],
                    1 => &[false],
                    _ => &[true, false],
                };
                for &plus in bottom {
                    lines.push((Line::Rail { top: false, plus }, y));
                    y += pitch;
                }
                for (line, y) in lines {
                    for row in 1..=self.rows {
                        let (name, group) = match line {
                            Line::Strip { letter: at } => {
                                let side = at / self.strip;
                                let first = letter(side * self.strip);
                                let last = letter(side * self.strip + self.strip - 1);
                                let span = if first == last {
                                    format!("{first}")
                                } else {
                                    format!("{first}-{last}")
                                };
                                (format!("{}{row}", letter(at)), format!("row {row} {span}"))
                            }
                            Line::Rail { top, plus } => {
                                let span = if self.split_after == 0 {
                                    String::new()
                                } else if row <= self.split_after {
                                    format!(" rows 1-{}", self.split_after)
                                } else {
                                    format!(" rows {}-{}", self.split_after + 1, self.rows)
                                };
                                (
                                    format!(
                                        "{}{}{row}",
                                        if top { 'T' } else { 'B' },
                                        if plus { 'P' } else { 'N' }
                                    ),
                                    format!(
                                        "{} {} rail{span}",
                                        if top { "top" } else { "bottom" },
                                        if plus { '+' } else { '-' }
                                    ),
                                )
                            }
                        };
                        out.push((name, group, [x(row), y]));
                    }
                }
            }
        }
        Ok(out)
    }

    /// The layout this pattern describes, keeping the jumper bends `current` declares: a new hole
    /// pattern is a new board, not a new set of jumpers.
    pub(crate) fn layout(&self, current: &LayoutDoc) -> Result<LayoutDoc, String> {
        let surface = match self.kind {
            Kind::Breadboard => Surface::Breadboard,
            Kind::Stripboard | Kind::Perfboard => Surface::Perfboard,
        };
        let board = if self.board.trim().is_empty() {
            current.board.clone()
        } else {
            self.board.trim().to_owned()
        };
        let mut doc = LayoutDoc::new(&board, self.pitch_nm);
        doc.jumpers = current.jumpers.clone();
        for (name, group, at) in self.holes()? {
            doc.define_hole(&name, &group, at, surface)
                .map_err(|e| e.to_string())?;
        }
        Ok(doc)
    }
}

/// The pattern as a builder reads it: what the board is, before anything is written.
pub(crate) fn describe(p: &Pattern) -> String {
    let rows = u64::from(p.rows);
    match p.kind {
        Kind::Breadboard => {
            let side = |s: u32| {
                let first = letter(s * p.strip);
                let last = letter(s * p.strip + p.strip - 1);
                if first == last {
                    format!("{first}")
                } else {
                    format!("{first}-{last}")
                }
            };
            let rails = match (p.rails, p.split_after) {
                (0, _) => ", and no supply rail".to_owned(),
                (n, 0) => format!(
                    ", and {} along each long edge, each rail one conductor",
                    if n == 1 {
                        "one supply rail"
                    } else {
                        "a + and a - supply rail"
                    }
                ),
                (n, s) => format!(
                    ", and {} along each long edge, every rail split between rows {s} and {}",
                    if n == 1 {
                        "one supply rail"
                    } else {
                        "a + and a - supply rail"
                    },
                    s + 1
                ),
            };
            format!(
                "A {}-row breadboard on a {} pitch: strips {} and {} in each numbered row either \
                 side of a {} centre gap{rails}. {} holes.",
                p.rows,
                mm(p.pitch_nm),
                side(0),
                side(1),
                mm(p.gap_nm),
                rows * (2 * u64::from(p.strip) + 2 * u64::from(p.rails))
            )
        }
        Kind::Stripboard => format!(
            "A stripboard on a {} pitch: {} copper strip(s), A to {}, each {} holes long. {} \
             holes; no centre gap and no supply rail.",
            mm(p.pitch_nm),
            p.strip,
            letter(p.strip - 1),
            p.rows,
            rows * u64::from(p.strip)
        ),
        Kind::Perfboard => format!(
            "A perfboard on a {} pitch: {} line(s) of {} isolated pads. {} holes, each its own \
             conductor; no centre gap and no supply rail.",
            mm(p.pitch_nm),
            p.strip,
            p.rows,
            rows * u64::from(p.strip)
        ),
    }
}

/// A length in millimetres as a builder reads it.
pub(crate) fn mm(nm: i64) -> String {
    format!("{} mm", nm as f64 / 1e6)
}

/// The length units a typed position or pitch may carry, nm each.
const LENGTH_UNITS: [(&str, f64); 7] = [
    ("mm", 1e6),
    ("cm", 1e7),
    ("µm", 1e3),
    ("um", 1e3),
    ("nm", 1.0),
    ("in", 25_400_000.0),
    ("mil", 25_400.0),
];

/// A typed length with its explicit unit, in whole nanometres: `2.54 mm`, `0.1 in` and `100 mil`
/// are all 2 540 000 nm. A bare number is refused: a length is never guessed in a unit the
/// builder did not write.
pub(crate) fn parse_length(text: &str) -> Result<i64, String> {
    let t = text.trim();
    let split = t
        .find(|c: char| !(c.is_ascii_digit() || matches!(c, '.' | '-' | '+')))
        .unwrap_or(t.len());
    let (number, unit) = (t[..split].trim(), t[split..].trim());
    let value: f64 = number
        .parse()
        .map_err(|_| format!("{t}: expected a number and a length unit (mm, in, mil, µm, nm)"))?;
    if unit.is_empty() {
        return Err(format!(
            "{t}: a length needs an explicit unit (mm, in, mil, µm, nm)"
        ));
    }
    let factor = LENGTH_UNITS
        .iter()
        .find(|(spelling, _)| *spelling == unit)
        .map(|(_, factor)| *factor)
        .ok_or_else(|| format!("{t}: {unit} is not a length unit; use mm, in, mil, µm or nm"))?;
    let nm = value * factor;
    if !nm.is_finite() || nm.abs() > lince_ecad::MAX_COORD as f64 {
        return Err(format!("{t}: outside a one-metre board"));
    }
    Ok(nm.round() as i64)
}

/// The board as the session holds it now: `None` when the project has no protoboard yet.
///
/// The blank seed of earlier builds (`ailuros.layout/1`) carries no holes, so it reads as an
/// empty board under the session's name.
pub(crate) fn board_of(session: &Session) -> Result<Option<LayoutDoc>, String> {
    let Some(bytes) = session.bytes_of(LAYOUT) else {
        return Ok(None);
    };
    match LayoutDoc::read(bytes) {
        Ok(doc) => Ok(Some(doc)),
        Err(e) => {
            let earlier = serde_json::from_slice::<serde_json::Value>(bytes)
                .ok()
                .and_then(|v| v.get("schema").and_then(|s| s.as_str()).map(str::to_owned))
                .is_some_and(|s| s == lince_ailuros_project::sources::EARLIER_LAYOUT_SCHEMA);
            if earlier {
                Ok(Some(LayoutDoc::new(session.display(), super::PITCH_NM)))
            } else {
                Err(format!("{LAYOUT} could not be read: {e}"))
            }
        }
    }
}

/// The contact table as the session holds it now. A table with only its header is empty.
pub(crate) fn contacts_of(session: &Session) -> Result<Contacts, String> {
    let Some(bytes) = session.bytes_of(CONTACTS) else {
        return Ok(Contacts::new());
    };
    let lines = std::str::from_utf8(bytes)
        .map(|text| text.lines().filter(|l| !l.trim().is_empty()).count())
        .unwrap_or(2);
    if lines <= 1 {
        return Ok(Contacts::new());
    }
    Contacts::read(bytes).map_err(|e| {
        format!("{CONTACTS} could not be read, so the holes it occupies are unknown: {e}")
    })
}

/// A board read once: its document, the bench's own layout of it (or why the bench cannot use
/// it, an empty board included) and its labelled breaks.
pub(crate) struct Board {
    pub(crate) doc: LayoutDoc,
    pub(crate) layout: Result<prototype::Layout, String>,
    pub(crate) breaks: Vec<prototype::Break>,
}

impl Board {
    pub(crate) fn of(doc: LayoutDoc) -> Board {
        let mut holes = doc.to_holes();
        // Show permanent bridges as part of the board. Keep the source
        // groups intact so removing a bridge can separate the lands again.
        for (name, group) in doc.conductors(None) {
            if let Some(hole) = holes.get_mut(name) {
                hole.group = group.to_owned();
            }
        }
        let layout = prototype::Layout::from_groups(holes, doc.pitch_nm);
        let breaks = layout.as_ref().map(|l| l.breaks()).unwrap_or_default();
        Board {
            doc,
            layout,
            breaks,
        }
    }
}

/// A hole name ordered as a builder counts: `TP2` before `TP10`.
fn natural(name: &str) -> (String, u64, String) {
    let start = name
        .find(|c: char| c.is_ascii_digit())
        .unwrap_or(name.len());
    let digits: String = name[start..]
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect();
    let rest = name[start + digits.len()..].to_owned();
    (
        name[..start].to_owned(),
        digits.parse().unwrap_or(u64::MAX),
        rest,
    )
}

/// What the pointer reveals at one hole: its conductive group, every hole joined to it, and the
/// breaks that separate it from each neighbouring conductor.
#[derive(Debug, PartialEq)]
pub(crate) struct Reveal {
    pub(crate) hole: String,
    pub(crate) group: String,
    /// Every hole of the group, the pointed one included, in counting order.
    pub(crate) joined: Vec<String>,
    /// Each neighbouring conductor, with the breaks to it as `inside | outside` pairs.
    pub(crate) apart: BTreeMap<String, Vec<String>>,
}

/// The holes joined to `hole`, from the conductive groups alone.
pub(crate) fn reveal(board: &Board, hole: &str) -> Result<Reveal, String> {
    let layout = board.layout.as_ref().map_err(|why| why.clone())?;
    let Some(at) = layout.holes().get(hole) else {
        return Err(format!("{hole} is not a hole of board {}", board.doc.board));
    };
    let mut joined: Vec<String> = layout
        .group_members(&at.group)
        .into_iter()
        .map(str::to_owned)
        .collect();
    joined.sort_by_key(|name| natural(name));
    let mut apart: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for gap in &board.breaks {
        let [a, b] = &gap.between;
        let (ga, gb) = (&layout.holes()[a].group, &layout.holes()[b].group);
        if *ga == at.group {
            apart
                .entry(gb.clone())
                .or_default()
                .push(format!("{a} | {b}"));
        } else if *gb == at.group {
            apart
                .entry(ga.clone())
                .or_default()
                .push(format!("{b} | {a}"));
        }
    }
    Ok(Reveal {
        hole: hole.to_owned(),
        group: at.group.clone(),
        joined,
        apart,
    })
}

/// `n thing` or `n things`.
fn count(n: usize, thing: &str) -> String {
    format!("{n} {thing}{}", if n == 1 { "" } else { "s" })
}

/// The reveal as a builder reads it.
pub(crate) fn reveal_text(r: &Reveal) -> String {
    let mut out = format!(
        "{} · {} · {}: {}",
        r.hole,
        r.group,
        count(r.joined.len(), "joined hole"),
        r.joined.join(", ")
    );
    for (other, pairs) in &r.apart {
        out.push_str(&format!(
            " · separate from {other} across {} ({})",
            count(pairs.len(), "break"),
            pairs.join(", ")
        ));
    }
    out.push_str(
        " · joined because the layout puts them in one conductive group; a printed colour is \
         never read",
    );
    out
}

/// Every break, labelled, grouped by the two conductors it separates.
pub(crate) fn breaks_text(board: &Board) -> String {
    let layout = match &board.layout {
        Ok(layout) => layout,
        Err(why) => return why.clone(),
    };
    let mut by_pair: BTreeMap<(String, String), Vec<String>> = BTreeMap::new();
    for gap in &board.breaks {
        let [a, b] = &gap.between;
        let (ga, gb) = (&layout.holes()[a].group, &layout.holes()[b].group);
        let (key, pair) = if ga <= gb {
            ((ga.clone(), gb.clone()), format!("{a} | {b}"))
        } else {
            ((gb.clone(), ga.clone()), format!("{b} | {a}"))
        };
        by_pair.entry(key).or_default().push(pair);
    }
    let mut out = format!(
        "{} between holes one pitch apart that are separate conductors",
        count(board.breaks.len(), "labelled break")
    );
    for ((g1, g2), pairs) in by_pair {
        out.push_str(&format!("\n{g1} | {g2}: {}", pairs.join(", ")));
    }
    out
}

/// The board in one line: what it is, how many holes, conductors and breaks.
fn summary(board: &Board) -> String {
    let doc = &board.doc;
    if doc.holes.is_empty() {
        return format!(
            "Board {} has no holes yet. Press Use offered board for the board below, or define a \
             hole pattern, pitch and conductive groups of your own.",
            doc.board
        );
    }
    match &board.layout {
        Ok(_) => format!(
            "Board {} · {} on a {} pitch · {} · {} · what touches comes from the conductive \
             groups alone; a printed colour is never read",
            doc.board,
            count(doc.holes.len(), "hole"),
            mm(doc.pitch_nm),
            count(doc.conductive_groups().len(), "conductive group"),
            count(board.breaks.len(), "labelled break")
        ),
        Err(why) => format!("Board {} cannot be used by the bench: {why}", doc.board),
    }
}

/// One change to the board a builder asks for.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Change {
    /// The board `Add → Protoboard` offers.
    Offered,
    /// A board defined by its numbers.
    Pattern(Pattern),
    /// A hole added, or an existing one moved or given another conductive group.
    Hole {
        name: String,
        group: String,
        at: [i64; 2],
    },
    /// A hole taken off the board.
    Remove(String),
    /// The hole-to-hole spacing the bench snaps to and counts breaks by, nm.
    Pitch(i64),
}

/// The whole new layout `change` makes of the session's board, and its bytes, or why nothing
/// would be written.
///
/// A board that would lose a hole the contact table occupies is refused, naming each lead: a
/// board is never changed out from under a lead or a jumper end. So is a board the bench could
/// not use (two holes in one place, no hole at all) and a change that writes no byte.
///
/// A project that has a contact table and no `bench/layout.json` (an opened example, a table
/// kept from another tool) takes a whole board, offered or defined, under that table; a single
/// hole or a pitch needs a board to change first.
pub(crate) fn propose(session: &Session, change: &Change) -> Result<(LayoutDoc, Vec<u8>), String> {
    let current = match (board_of(session)?, change) {
        (Some(doc), _) => doc,
        (None, Change::Offered | Change::Pattern(_)) => {
            LayoutDoc::new(session.display(), super::PITCH_NM)
        }
        (None, _) => {
            return Err(
                "this project has no protoboard yet; choose Add → Add protoboard, or press Use \
                 offered board"
                    .to_owned(),
            );
        }
    };
    let contacts = contacts_of(session)?;
    let next = match change {
        Change::Offered => Pattern::offered(&current.board).layout(&current)?,
        Change::Pattern(pattern) => pattern.layout(&current)?,
        Change::Hole { name, group, at } => {
            let mut doc = current.clone();
            let name = name.trim();
            // A moved hole keeps what it is drilled into; a new one takes the board's.
            let surface = doc
                .holes
                .get(name)
                .or_else(|| doc.holes.values().next())
                .map_or(Surface::Breadboard, |hole| hole.surface);
            doc.holes.remove(name);
            doc.define_hole(name, group.trim(), *at, surface)
                .map_err(|e| e.to_string())?;
            doc
        }
        Change::Remove(name) => {
            let mut doc = current.clone();
            if doc.holes.remove(name).is_none() {
                return Err(format!("{name} is not a hole of board {}", doc.board));
            }
            doc
        }
        Change::Pitch(pitch) => {
            let mut doc = current.clone();
            doc.pitch_nm = *pitch;
            doc
        }
    };
    let lost: Vec<String> = contacts
        .occupied()
        .into_iter()
        .filter(|(socket, _)| !next.holes.contains_key(*socket))
        .map(|(socket, lead)| format!("{socket} ({lead})"))
        .collect();
    if !lost.is_empty() {
        return Err(format!(
            "the contact table occupies {} this board would not have: {}. Vacate them first; a \
             board is never changed under a lead or a jumper end",
            count(lost.len(), "hole"),
            lost.join(", ")
        ));
    }
    prototype::Layout::from_groups(next.to_holes(), next.pitch_nm)
        .map_err(|why| format!("the bench could not use this board: {why}"))?;
    let bytes = next
        .write()
        .map_err(|e| format!("{LAYOUT} could not be written: {e}"))?;
    if session.bytes_of(LAYOUT) == Some(bytes.as_slice()) {
        return Err("the board is already exactly this".to_owned());
    }
    Ok((next, bytes))
}

/// Proposes `change` and applies it as one guarded edit, or says why nothing was written.
fn act(w: &mut World, view: &Rc<Castle>, what: &str, change: Change) {
    let Some(shared) = view.shared(w) else {
        return view.say(w, "Open or start a project first.");
    };
    let proposed = propose(&shared.session.borrow(), &change);
    match proposed {
        Ok((_, bytes)) => apply_edit(
            w,
            view,
            &shared,
            what,
            Edit::Source {
                path: LAYOUT.to_owned(),
                bytes,
            },
        ),
        Err(why) => view.say(w, format!("{what} wrote nothing: {why}.")),
    }
}

/// The board read once per change of its bytes, shared by the labels and the drawing of a view.
#[derive(Clone, Default)]
struct Cache(Rc<RefCell<Option<(u64, Rc<Result<Option<Board>, String>>)>>>);

impl Cache {
    fn now(&self, session: &Session) -> Rc<Result<Option<Board>, String>> {
        let key = digest(session.bytes_of(LAYOUT));
        if let Some((at, board)) = self.0.borrow().as_ref()
            && *at == key
        {
            return board.clone();
        }
        let board = Rc::new(board_of(session).map(|doc| doc.map(Board::of)));
        *self.0.borrow_mut() = Some((key, board.clone()));
        board
    }
}

/// A digest of the layout's bytes: the drawing is rebuilt when, and only when, they change.
fn digest(bytes: Option<&[u8]>) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    bytes.hash(&mut hasher);
    hasher.finish()
}

/// The Protoboard group.
pub(crate) fn controls(w: &mut World, body: NodeIdx, view: &Rc<Castle>, overlay: &Overlay) {
    let section = group(w, body, "Protoboard");
    // The hole under this view's pointer, or the one typed into `Reveal hole`.
    let pointer: Signal<Option<String>> = w.signal(None);
    let cache = Cache::default();
    {
        let v = view.clone();
        let cache = cache.clone();
        value(w, section, "Protoboard board", move |w| {
            let Some(shared) = v.shared(w) else {
                return Arc::from(
                    "No project opened. Start or open a project, then choose Add → Add protoboard.",
                );
            };
            let _ = w.get(shared.turn);
            let board = cache.now(&shared.session.borrow());
            Arc::from(match &*board {
                Ok(Some(board)) => summary(board),
                Ok(None) => "This project has no protoboard yet. Choose Add → Add protoboard: it \
                             seeds an empty board, and this group offers one. A project with a \
                             contact table and no board takes Use offered board directly."
                    .to_owned(),
                Err(why) => why.clone(),
            })
        });
    }
    offer(w, section, view);
    let pitch = define(w, section, view);
    by_hand(w, section, view, pitch);
    drawing(w, section, view, pointer, &cache, overlay);
    revealed(w, section, view, pointer, &cache);
}

/// `Use offered board`, and what it offers.
fn offer(w: &mut World, section: NodeIdx, view: &Rc<Castle>) {
    let row = look::wrap_row(w, section);
    let v = view.clone();
    look::button(w, row, "Use offered board", move |w| {
        act(w, &v, "Use offered board", Change::Offered)
    });
    let offered = describe(&Pattern::offered(""));
    value(w, section, "Offered board", move |_| {
        Arc::from(format!(
            "{offered} Nothing is written until Use offered board; Undo takes it back."
        ))
    });
}

/// A captioned one-line field.
fn field(w: &mut World, row: NodeIdx, name: &str, initial: &str, width: f32) -> NodeIdx {
    let column = look::column(w, row, 2.);
    caption(w, column, name);
    look::input(
        w,
        column,
        LayoutStyle::default().w(Sizing::Fixed(width)),
        name,
        initial,
        64,
    )
}

/// A whole number typed into `name`.
fn whole(text: &str, name: &str) -> Result<u32, String> {
    text.trim()
        .parse::<u32>()
        .map_err(|_| format!("{name}: {text} is not a whole number"))
}

/// A board defined by its numbers: previewed with every parsed quantity, accepted only as
/// previewed. Answers the `Pitch` field, which `Set pitch` also reads.
fn define(w: &mut World, section: NodeIdx, view: &Rc<Castle>) -> NodeIdx {
    let row = look::wrap_row(w, section);
    let board = field(w, row, "Board identity", "", 160.);
    let kind = field(w, row, "Pattern", "breadboard", 110.);
    let rows = field(w, row, "Rows", "30", 60.);
    let strip = field(w, row, "Strip holes", "5", 60.);
    let pitch = field(w, row, "Pitch", "2.54 mm", 90.);
    let gap = field(w, row, "Centre gap", "7.62 mm", 90.);
    let rails = field(w, row, "Rails per side", "2", 60.);
    let split = field(w, row, "Split rails after row", "15", 60.);
    let shown = w.signal(Arc::<str>::from(
        "Type a pattern and press Preview board: every parsed quantity is shown before anything \
         is written.",
    ));
    let pending: Rc<RefCell<Option<Pattern>>> = Rc::default();
    let buttons = look::wrap_row(w, section);
    {
        let v = view.clone();
        let pending = pending.clone();
        look::button(w, buttons, "Preview board", move |w| {
            pending.borrow_mut().take();
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let text = |w: &World, f: NodeIdx| look::field_text(w, f);
            let read = || -> Result<(Pattern, Vec<String>), String> {
                let kind = Kind::parse(&text(w, kind))?;
                let pitch_text = text(w, pitch);
                let pitch_nm = parse_length(&pitch_text).map_err(|e| format!("Pitch: {e}"))?;
                let mut lines = vec![
                    format!("Pattern: {}", kind.name()),
                    format!("Pitch: {pitch_text} = {} ({pitch_nm} nm)", mm(pitch_nm)),
                ];
                let (gap_nm, rails, split_after) = if kind == Kind::Breadboard {
                    let gap_text = text(w, gap);
                    let gap_nm = parse_length(&gap_text).map_err(|e| format!("Centre gap: {e}"))?;
                    lines.push(format!(
                        "Centre gap: {gap_text} = {} ({} pitches)",
                        mm(gap_nm),
                        gap_nm as f64 / pitch_nm as f64
                    ));
                    (
                        gap_nm,
                        whole(&text(w, rails), "Rails per side")?,
                        whole(&text(w, split), "Split rails after row")?,
                    )
                } else {
                    lines.push(format!(
                        "Centre gap, rails and rail split: not part of a {}",
                        kind.name()
                    ));
                    (0, 0, 0)
                };
                let typed = text(w, board);
                Ok((
                    Pattern {
                        kind,
                        board: typed,
                        rows: whole(&text(w, rows), "Rows")?,
                        strip: whole(&text(w, strip), "Strip holes")?,
                        pitch_nm,
                        gap_nm,
                        rails,
                        split_after,
                    },
                    lines,
                ))
            };
            let said = match read() {
                Ok((pattern, mut lines)) => {
                    let proposed =
                        propose(&shared.session.borrow(), &Change::Pattern(pattern.clone()));
                    match proposed {
                        Ok((doc, _)) => {
                            let board = Board::of(doc);
                            lines.push(describe(&pattern));
                            lines.push(format!(
                                "Board {} · Holes: {} · conductive groups: {} · labelled \
                                 breaks: {}",
                                board.doc.board,
                                board.doc.holes.len(),
                                board.doc.conductive_groups().len(),
                                board.breaks.len()
                            ));
                            lines.push("Nothing is written until Accept board.".to_owned());
                            *pending.borrow_mut() = Some(pattern);
                            lines.join("\n")
                        }
                        Err(why) => format!("{}\nNot accepted: {why}.", lines.join("\n")),
                    }
                }
                Err(why) => format!("Not accepted: {why}."),
            };
            w.set(shown, Arc::from(said));
            v.say(w, "Board previewed. Nothing is written until Accept board.");
        });
    }
    {
        let v = view.clone();
        let pending = pending.clone();
        look::button(w, buttons, "Accept board", move |w| {
            let Some(pattern) = pending.borrow_mut().take() else {
                return v.say(
                    w,
                    "Press Preview board first: a board is accepted only as it was previewed.",
                );
            };
            act(w, &v, "Accept board", Change::Pattern(pattern));
            w.set(
                shown,
                Arc::from(
                    "The previewed board was submitted; the notice says whether it was written. \
                     Preview again to change the board.",
                ),
            );
        });
    }
    value(w, section, "Board preview", move |w| w.get(shown));
    pitch
}

/// Holes one at a time: any pattern, any conductive grouping, and the pitch itself.
fn by_hand(w: &mut World, section: NodeIdx, view: &Rc<Castle>, pitch: NodeIdx) {
    let row = look::wrap_row(w, section);
    let name = field(w, row, "Hole", "", 70.);
    let conductor = field(w, row, "Conductive group", "", 160.);
    let x = field(w, row, "Board hole x", "", 90.);
    let y = field(w, row, "Board hole y", "", 90.);
    let shown = w.signal(Arc::<str>::from(
        "Name a hole, its conductive group and its position with units. Holes of one group are \
         one conductor; nothing else joins them.",
    ));
    let buttons = look::wrap_row(w, section);
    {
        let v = view.clone();
        look::button(w, buttons, "Define hole", move |w| {
            let hole = look::field_text(w, name);
            let group = look::field_text(w, conductor);
            let (xt, yt) = (look::field_text(w, x), look::field_text(w, y));
            let at = parse_length(&xt)
                .map_err(|e| format!("Hole x: {e}"))
                .and_then(|x| Ok([x, parse_length(&yt).map_err(|e| format!("Hole y: {e}"))?]));
            match at {
                Ok(at) => {
                    w.set(
                        shown,
                        Arc::from(format!(
                            "{hole} at ({}, {}) in conductive group {group}",
                            mm(at[0]),
                            mm(at[1])
                        )),
                    );
                    act(
                        w,
                        &v,
                        "Define hole",
                        Change::Hole {
                            name: hole,
                            group,
                            at,
                        },
                    );
                }
                Err(why) => {
                    w.set(shown, Arc::from(format!("Not accepted: {why}.")));
                    v.say(w, format!("Define hole wrote nothing: {why}."));
                }
            }
        });
    }
    {
        let v = view.clone();
        look::button(w, buttons, "Remove hole", move |w| {
            let hole = look::field_text(w, name);
            w.set(shown, Arc::from(format!("Remove {hole}")));
            act(w, &v, "Remove hole", Change::Remove(hole));
        });
    }
    {
        let v = view.clone();
        look::button(w, buttons, "Set pitch", move |w| {
            let typed = look::field_text(w, pitch);
            match parse_length(&typed) {
                Ok(nm) => {
                    w.set(
                        shown,
                        Arc::from(format!("Pitch: {typed} = {} ({nm} nm)", mm(nm))),
                    );
                    act(w, &v, "Set pitch", Change::Pitch(nm));
                }
                Err(why) => {
                    w.set(shown, Arc::from(format!("Not accepted: Pitch: {why}.")));
                    v.say(w, format!("Set pitch wrote nothing: {why}."));
                }
            }
        });
    }
    value(w, section, "Hole entry", move |w| w.get(shown));
}

/// How a hole is drawn: its shape says its state, so the tint carries nothing alone.
#[derive(Clone, Copy, PartialEq)]
enum Shown {
    /// A separate conductor: a hollow square.
    Apart,
    /// Joined to the hole under the pointer: a filled circle.
    Joined,
    /// The hole under the pointer: a filled circle with a heavy ring.
    Pointed,
    /// A staged lead previewed here: a hollow circle with a heavy ring.
    Lead,
    /// The staged part's first lead, pin 1, previewed here: a filled square with a heavy ring.
    LeadFirst,
    /// A staged lead whose hole another lead holds: a filled danger square.
    Blocked,
    /// A staged lead that cannot sit here: a hollow danger square with a heavy edge.
    Incompatible,
    /// A lead of the selected terminal: a hollow square with a heavy accent edge.
    Boxed,
    /// On the selected terminal's actual strip: a filled square in the connection tint.
    Strip,
    /// A lead of its intended net: a hollow rounded square with a heavy warning edge.
    Net,
    /// A lead in only one of the two sets: a filled warning circle with a heavy danger ring.
    Disagrees,
    /// On the supply side of the traced round trip: a filled accent rounded square with a heavy
    /// ink edge.
    Supply,
    /// On the return side of the traced round trip: a filled ink rounded square with a thin edge.
    Return,
}

impl Shown {
    fn visual(self, size: f32) -> Visual {
        match self {
            Shown::Apart => Visual {
                fill: 0,
                border_colour: look::INK,
                border: 1.0,
                radius: 0.0,
                shadow: None,
            },
            Shown::Joined => Visual {
                fill: look::ACCENT,
                border_colour: look::INK,
                border: 1.0,
                radius: size / 2.0,
                shadow: None,
            },
            Shown::Pointed => Visual {
                fill: look::INK,
                border_colour: look::ACCENT,
                border: 2.5,
                radius: size / 2.0,
                shadow: None,
            },
            Shown::Lead => Visual {
                fill: 0,
                border_colour: look::ACCENT,
                border: 2.5,
                radius: size / 2.0,
                shadow: None,
            },
            Shown::LeadFirst => Visual {
                fill: look::ACCENT,
                border_colour: look::INK,
                border: 2.5,
                radius: 0.0,
                shadow: None,
            },
            Shown::Blocked => Visual {
                fill: look::DANGER,
                border_colour: look::INK,
                border: 1.0,
                radius: 0.0,
                shadow: None,
            },
            Shown::Incompatible => Visual {
                fill: 0,
                border_colour: look::DANGER,
                border: 2.5,
                radius: 0.0,
                shadow: None,
            },
            Shown::Boxed => Visual {
                fill: 0,
                border_colour: look::ACCENT,
                border: 3.0,
                radius: 0.0,
                shadow: None,
            },
            Shown::Strip => Visual {
                fill: look::CONNECTION_FILL,
                border_colour: look::CONNECTIONS,
                border: 1.5,
                radius: 0.0,
                shadow: None,
            },
            Shown::Net => Visual {
                fill: 0,
                border_colour: look::WARNING,
                border: 2.5,
                radius: size / 4.0,
                shadow: None,
            },
            Shown::Disagrees => Visual {
                fill: look::WARNING,
                border_colour: look::DANGER,
                border: 2.5,
                radius: size / 2.0,
                shadow: None,
            },
            Shown::Supply => Visual {
                fill: look::ACCENT,
                border_colour: look::INK,
                border: 2.5,
                radius: size / 4.0,
                shadow: None,
            },
            Shown::Return => Visual {
                fill: look::INK,
                border_colour: look::INK,
                border: 1.0,
                radius: size / 4.0,
                shadow: None,
            },
        }
    }

    /// How a staged or selected lead's mark is drawn.
    fn of(mark: &Mark) -> Shown {
        match mark {
            Mark::Lead { first: true, .. } => Shown::LeadFirst,
            Mark::Lead { first: false, .. } => Shown::Lead,
            Mark::Blocked(_) => Shown::Blocked,
            Mark::Incompatible(_) => Shown::Incompatible,
            Mark::Boxed(_) => Shown::Boxed,
            Mark::Strip(_) => Shown::Strip,
            Mark::Net(_) => Shown::Net,
            Mark::Disagrees(_) => Shown::Disagrees,
            Mark::Supply(_) => Shown::Supply,
            Mark::Return(_) => Shown::Return,
        }
    }

    fn text(self) -> &'static str {
        match self {
            Shown::Apart => "separate conductor",
            Shown::Joined => "joined to the hole under the pointer",
            Shown::Pointed => "under the pointer",
            Shown::Lead => "staged lead",
            Shown::LeadFirst => "staged first lead",
            Shown::Blocked => "staged lead, blocked",
            Shown::Incompatible => "staged lead, incompatible",
            Shown::Boxed => "selected terminal's lead",
            Shown::Strip => "actual strip",
            Shown::Net => "intended net",
            Shown::Disagrees => "disagreement",
            Shown::Supply => "supply side of the traced round trip",
            Shown::Return => "return side of the traced round trip",
        }
    }
}

/// The board drawn from its layout: one control per hole, which reveals its conductor under the
/// pointer and selects its contact when pressed, and one labelled mark per break.
fn drawing(
    w: &mut World,
    section: NodeIdx,
    view: &Rc<Castle>,
    pointer: Signal<Option<String>>,
    cache: &Cache,
    overlay: &Overlay,
) {
    let host = look::column(w, section, 4.);
    let keys = view.clone();
    let built = view.clone();
    let cache = cache.clone();
    let overlay = overlay.clone();
    look::keyed(
        w,
        host,
        move |w| {
            let Some(shared) = keys.shared(w) else {
                return vec![0u64];
            };
            let _ = w.get(shared.turn);
            let session = shared.session.borrow();
            vec![digest(session.bytes_of(LAYOUT)).wrapping_add(1)]
        },
        move |w, parent, _| {
            let column = look::column(w, parent, 4.);
            let Some(shared) = built.shared(w) else {
                look::paragraph(
                    w,
                    column,
                    look::SMALL,
                    look::MUTED,
                    "Start or open a project and choose Add → Add protoboard to see its board.",
                );
                return column;
            };
            let now = cache.now(&shared.session.borrow());
            let board = match &*now {
                Ok(Some(board)) if !board.doc.holes.is_empty() && board.layout.is_ok() => board,
                Ok(Some(board)) => {
                    look::paragraph(w, column, look::SMALL, look::MUTED, &summary(board));
                    return column;
                }
                Ok(None) => {
                    look::paragraph(
                        w,
                        column,
                        look::SMALL,
                        look::MUTED,
                        "This project has no protoboard yet.",
                    );
                    return column;
                }
                Err(why) => {
                    look::paragraph(w, column, look::SMALL, look::MUTED, why);
                    return column;
                }
            };
            draw(w, column, &shared, board, pointer, &overlay);
            column
        },
    );
}

/// The holes and breaks of `board`, at a scale where one pitch is [`PX_PER_PITCH`] pixels unless
/// the board would not fit.
fn draw(
    w: &mut World,
    column: NodeIdx,
    shared: &Rc<crate::driver::ailuros_project::Shared>,
    board: &Board,
    pointer: Signal<Option<String>>,
    overlay: &Overlay,
) {
    let doc = &board.doc;
    let Ok(layout) = &board.layout else { return };
    let (mut lo, mut hi) = ([i64::MAX; 2], [i64::MIN; 2]);
    for hole in doc.holes.values() {
        for axis in 0..2 {
            lo[axis] = lo[axis].min(hole.at[axis]);
            hi[axis] = hi[axis].max(hole.at[axis]);
        }
    }
    let span = [(hi[0] - lo[0]) as f64, (hi[1] - lo[1]) as f64];
    let mut scale = PX_PER_PITCH / doc.pitch_nm as f64;
    if span[0] * scale > MAX_W {
        scale = MAX_W / span[0];
    }
    if span[1] * scale > MAX_H {
        scale = MAX_H / span[1];
    }
    let size = (doc.pitch_nm as f64 * scale * 0.6).clamp(3.0, 9.0) as f32;
    let place = |at: [i64; 2]| -> [f32; 2] {
        [
            MARGIN + ((at[0] - lo[0]) as f64 * scale) as f32,
            MARGIN + ((at[1] - lo[1]) as f64 * scale) as f32,
        ]
    };
    let canvas = w.node(
        column,
        NodeKind::Box,
        LayoutStyle {
            dir: Dir::Free,
            ..LayoutStyle::default()
        }
        .fixed(
            (span[0] * scale) as f32 + 2.0 * MARGIN,
            (span[1] * scale) as f32 + 2.0 * MARGIN,
        ),
        Visual {
            fill: 0,
            border_colour: look::BORDER,
            border: look::LINE,
            radius: 0.0,
            shadow: None,
        },
    );
    w.semantics(
        canvas,
        Semantics {
            role: Role::Group,
            name: Some("Protoboard view".into()),
            ..Default::default()
        },
    );
    // Each break first, so the holes sit above the marks: a bar across the gap between the two
    // holes it separates, labelled with the two conductors.
    for gap in &board.breaks {
        let [a, b] = &gap.between;
        let (pa, pb) = (place(doc.holes[a].at), place(doc.holes[b].at));
        let mid = [(pa[0] + pb[0]) / 2.0, (pa[1] + pb[1]) / 2.0];
        let across = (pa[0] - pb[0]).abs() >= (pa[1] - pb[1]).abs();
        let (bw, bh) = if across {
            (2.0, size * 1.4)
        } else {
            (size * 1.4, 2.0)
        };
        let mark = w.node(
            canvas,
            NodeKind::Box,
            LayoutStyle {
                free_pos: [mid[0] - bw / 2.0, mid[1] - bh / 2.0],
                ..LayoutStyle::default().fixed(bw, bh)
            },
            Visual {
                fill: look::DANGER,
                ..Visual::NONE
            },
        );
        w.semantics(
            mark,
            Semantics {
                role: Role::Image,
                name: Some(format!("Break {a} | {b}: {}", gap.label).into()),
                ..Default::default()
            },
        );
    }
    let mut holes: Vec<(NodeIdx, String, String)> = Vec::with_capacity(doc.holes.len());
    // The hole controls of this drawing, for a dragged part to find the hole it is dropped on.
    overlay.holes.borrow_mut().clear();
    for (name, hole) in &doc.holes {
        let p = place(hole.at);
        let n = w.node(
            canvas,
            NodeKind::Box,
            LayoutStyle {
                free_pos: [p[0] - size / 2.0, p[1] - size / 2.0],
                ..LayoutStyle::default().fixed(size, size)
            },
            Shown::Apart.visual(size),
        );
        {
            let shared = shared.clone();
            let hole = name.clone();
            look::make_button(w, n, Some(format!("Hole {name}").into()), move |w| {
                // Pressing a hole selects its contact for every view of the session and
                // reveals its conductor, as pointing at it does.
                *shared.work.hole.borrow_mut() = hole.clone();
                shared.select(
                    w,
                    Some(crate::driver::named_nets::graph::contact_ref(
                        &shared.project,
                        &hole,
                    )),
                );
                w.set(pointer, Some(hole.clone()));
            });
        }
        // Escape on a hole cancels a staged placement, as on every staging control.
        overlay.escape(w, n);
        overlay.holes.borrow_mut().push((n, name.clone()));
        {
            let hole = name.clone();
            w.on_hover(n, move |w, _, over| {
                if over {
                    w.set(pointer, Some(hole.clone()));
                } else if w.peek(pointer).flatten().as_deref() == Some(hole.as_str()) {
                    w.set(pointer, None);
                }
            });
        }
        holes.push((n, name.clone(), layout.holes()[name].group.clone()));
    }
    let holes = Rc::new(holes);
    let last: Rc<RefCell<BTreeMap<NodeIdx, (Shown, String)>>> = Rc::default();
    let marks = overlay.marks;
    w.effect(move |w| {
        let at = w.get(pointer);
        // A staged lead or a selected terminal's lead is drawn over the pointer's reveal.
        let marked = w.get(marks);
        let joined = at
            .as_ref()
            .and_then(|name| holes.iter().find(|h| h.1 == *name))
            .map(|h| h.2.clone());
        let mut last = last.borrow_mut();
        for (n, name, group) in holes.iter() {
            let mark = marked.get(name);
            let state = if let Some(mark) = mark {
                Shown::of(mark)
            } else if at.as_deref() == Some(name.as_str()) {
                Shown::Pointed
            } else if joined.as_deref() == Some(group.as_str()) {
                Shown::Joined
            } else {
                Shown::Apart
            };
            let said = match mark {
                Some(mark) => format!("{} · {} · {group}", state.text(), mark.text()),
                None => format!("{} · {group}", state.text()),
            };
            // Only the holes whose state moved are touched: a pointer crossing a board of a few
            // hundred holes restyles the two conductors it leaves and enters.
            if last
                .get(n)
                .is_some_and(|(was, text)| *was == state && *text == said)
            {
                continue;
            }
            last.insert(*n, (state, said.clone()));
            w.set_visual(*n, state.visual(size));
            w.semantics(
                *n,
                Semantics {
                    role: Role::Button,
                    name: Some(format!("Hole {name}").into()),
                    value: Some(said.into()),
                    ..Default::default()
                },
            );
        }
    });
}

/// What the pointer reveals, the keyboard's way to the same reveal, and every break listed.
fn revealed(
    w: &mut World,
    section: NodeIdx,
    view: &Rc<Castle>,
    pointer: Signal<Option<String>>,
    cache: &Cache,
) {
    let row = look::wrap_row(w, section);
    let typed = field(w, row, "Reveal hole", "", 80.);
    let reveal_typed = move |w: &mut World| {
        let hole = look::field_text(w, typed);
        w.set(pointer, (!hole.is_empty()).then_some(hole));
    };
    look::on_submit(w, typed, reveal_typed);
    look::button(w, row, "Reveal", reveal_typed);
    {
        let v = view.clone();
        let cache = cache.clone();
        value(w, section, "Joined under pointer", move |w| {
            let at = w.get(pointer);
            let Some(shared) = v.shared(w) else {
                return Arc::from("No project opened.");
            };
            let _ = w.get(shared.turn);
            let now = cache.now(&shared.session.borrow());
            let Some(hole) = at else {
                return Arc::from(
                    "Nothing is under the pointer. Point at a hole, or type its name in Reveal \
                     hole, to see every hole joined to it.",
                );
            };
            Arc::from(match &*now {
                Ok(Some(board)) => match reveal(board, &hole) {
                    Ok(r) => reveal_text(&r),
                    Err(why) => why,
                },
                Ok(None) => "This project has no protoboard yet.".to_owned(),
                Err(why) => why.clone(),
            })
        });
    }
    {
        let v = view.clone();
        let cache = cache.clone();
        value(w, section, "Breaks", move |w| {
            let Some(shared) = v.shared(w) else {
                return Arc::from("No project opened.");
            };
            let _ = w.get(shared.turn);
            let now = cache.now(&shared.session.borrow());
            Arc::from(match &*now {
                Ok(Some(board)) if board.layout.is_ok() => breaks_text(board),
                Ok(Some(board)) => summary(board),
                Ok(None) => "This project has no protoboard yet.".to_owned(),
                Err(why) => why.clone(),
            })
        });
    }
}

/// The conductive group a hole belongs to on the session's board, as a builder reads it.
pub(crate) fn conductor_of(session: &Session, hole: &str) -> String {
    match board_of(session) {
        Ok(Some(doc)) => match doc.conductors(None).get(hole) {
            Some(group) => format!("conductive group {group} of board {}", doc.board),
            None => format!("no such hole on board {}", doc.board),
        },
        Ok(None) => "no protoboard yet; choose Add → Add protoboard".to_owned(),
        Err(why) => why,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_ailuros_project::session::Seed;

    const PITCH: i64 = 2_540_000;

    fn offered() -> Board {
        Board::of(
            Pattern::offered("Bench")
                .layout(&LayoutDoc::new("Bench", PITCH))
                .expect("the offered board"),
        )
    }

    /// Previews and applies one edit as `apply_edit` does.
    fn apply(session: &mut Session, path: &str, bytes: Vec<u8>) {
        let preview = session
            .preview(&Edit::Source {
                path: path.to_owned(),
                bytes,
            })
            .expect("the edit previews");
        session.apply(preview).expect("the edit applies");
    }

    /// The offered board, counted by hand: 30 rows of A–J plus four rail lines is 30 × 14 = 420
    /// holes; 60 strips plus four rails split in two is 68 conductors. A break is two holes one
    /// pitch apart on different conductors: 10 strip lines × 29 row boundaries = 290, the four
    /// rail splits, and 30 + 30 between the two rails of each edge, 354 in all. The centre gap is
    /// a DIP's 0.3 in, 7.62 mm.
    #[test]
    fn the_offered_board_has_a_visible_centre_gap_and_split_rails() {
        let board = offered();
        let doc = &board.doc;
        assert_eq!(doc.holes.len(), 420);
        assert_eq!(doc.pitch_nm, PITCH);
        assert_eq!(doc.conductive_groups().len(), 68);
        assert_eq!(board.breaks.len(), 354);

        let (e1, f1) = (doc.holes["E1"].at, doc.holes["F1"].at);
        assert_eq!(f1[1] - e1[1], 7_620_000, "the centre gap is 7.62 mm");
        assert!(
            !doc.holes
                .values()
                .any(|h| h.at[0] == e1[0] && h.at[1] > e1[1] && h.at[1] < f1[1]),
            "no hole lies in the centre gap, so it is visible"
        );
        assert_ne!(doc.holes["E1"].group, doc.holes["F1"].group);

        let split = board
            .breaks
            .iter()
            .find(|b| b.between == ["TP15".to_owned(), "TP16".to_owned()])
            .expect("the top + rail is split between rows 15 and 16");
        assert_eq!(
            split.label,
            "top + rail rows 1-15 and top + rail rows 16-30 are separate conductors"
        );
        assert!(
            breaks_text(&board)
                .contains("top + rail rows 1-15 | top + rail rows 16-30: TP15 | TP16")
        );

        // Under the pointer: the left half of the top + rail, and nothing a printed stripe would
        // suggest — not its right half, not the bottom + rail.
        let r = reveal(&board, "TP3").expect("TP3 is a hole");
        assert_eq!(r.group, "top + rail rows 1-15");
        let expected: Vec<String> = (1..=15).map(|n| format!("TP{n}")).collect();
        assert_eq!(r.joined, expected);
        assert!(!r.joined.iter().any(|n| n.starts_with("BP") || n == "TP16"));
        assert_eq!(r.apart["top + rail rows 16-30"], ["TP15 | TP16"]);
        assert_eq!(r.apart["top - rail rows 1-15"].len(), 15);

        let r = reveal(&board, "C6").expect("C6 is a hole");
        assert_eq!(r.group, "row 6 A-E");
        assert_eq!(r.joined, ["A6", "B6", "C6", "D6", "E6"]);
        assert!(reveal_text(&r).starts_with("C6 · row 6 A-E · 5 joined holes: A6, B6, C6, D6, E6"));
    }

    /// Another pattern, pitch and grouping, counted by hand. A 20 × 8 stripboard on 0.1 in has
    /// 160 holes in 8 strips and 7 × 20 = 140 breaks. A 4 × 3 perfboard on 2 mm has 12 holes,
    /// each its own conductor, and 3 × 3 + 4 × 2 = 17 breaks; B2 sits one pitch in on each axis.
    #[test]
    fn a_builder_defines_another_pattern_pitch_and_conductive_groups() {
        let empty = LayoutDoc::new("Own", PITCH);
        let strips = Pattern {
            kind: Kind::Stripboard,
            board: "Strips".to_owned(),
            rows: 20,
            strip: 8,
            pitch_nm: parse_length("0.1 in").expect("a length"),
            gap_nm: 0,
            rails: 0,
            split_after: 0,
        };
        let board = Board::of(strips.layout(&empty).expect("a stripboard"));
        assert_eq!(board.doc.board, "Strips");
        assert_eq!(board.doc.holes.len(), 160);
        assert_eq!(board.doc.conductive_groups().len(), 8);
        assert_eq!(board.breaks.len(), 140);
        assert_eq!(reveal(&board, "C7").expect("C7").joined.len(), 20);

        let pads = Pattern {
            kind: Kind::Perfboard,
            board: String::new(),
            rows: 4,
            strip: 3,
            pitch_nm: parse_length("2 mm").expect("a length"),
            gap_nm: 0,
            rails: 0,
            split_after: 0,
        };
        let board = Board::of(pads.layout(&empty).expect("a perfboard"));
        assert_eq!(
            board.doc.board, "Own",
            "an empty identity keeps the board's own"
        );
        assert_eq!(board.doc.pitch_nm, 2_000_000);
        assert_eq!(board.doc.holes.len(), 12);
        assert_eq!(board.doc.holes["B2"].at, [2_000_000, 2_000_000]);
        assert_eq!(reveal(&board, "B2").expect("B2").joined, ["B2"]);
        assert_eq!(board.breaks.len(), 17);
        let mut joined = board.doc;
        joined.bridges.insert(["A2".into(), "B2".into()]);
        let board = Board::of(joined);
        assert_eq!(reveal(&board, "B2").unwrap().joined, ["A2", "B2"]);
        assert_eq!(board.breaks.len(), 16);
        assert_ne!(board.doc.holes["A2"].group, board.doc.holes["B2"].group);

        // A pattern the bench could not use is refused by the number that is wrong.
        let mut wrong = Pattern::offered("Bench");
        wrong.split_after = 30;
        assert!(
            wrong
                .holes()
                .expect_err("no row 31")
                .starts_with("Split rails after row")
        );
        wrong.split_after = 15;
        wrong.gap_nm = PITCH - 1;
        assert!(
            wrong
                .holes()
                .expect_err("a gap under a pitch")
                .starts_with("Centre gap")
        );
    }

    #[test]
    fn a_typed_length_needs_its_unit() {
        assert_eq!(parse_length("2.54 mm"), Ok(2_540_000));
        assert_eq!(parse_length("0.1 in"), Ok(2_540_000));
        assert_eq!(parse_length("100 mil"), Ok(2_540_000));
        assert_eq!(parse_length("-2.54mm"), Ok(-2_540_000));
        assert!(
            parse_length("2.54").is_err(),
            "a bare number is never given a unit"
        );
        assert!(parse_length("2.54 Ω").is_err());
    }

    /// The builder's route over a real session: Add → Protoboard seeds an empty board, the offer
    /// is one guarded edit, a hole of the builder's own joins the conductor its group names
    /// wherever it sits, an occupied hole is never removed, and Undo walks every step back.
    #[test]
    fn the_offered_board_is_one_guarded_edit_and_an_occupied_hole_stays() {
        let (mut session, _) =
            Session::new_project("Bench", Seed::Protoboard).expect("a new project");
        let seeded = board_of(&session).expect("it reads").expect("a layout");
        assert!(seeded.holes.is_empty(), "Add seeds an empty board");

        let (doc, bytes) = propose(&session, &Change::Offered).expect("the offer");
        assert_eq!(doc.holes.len(), 420);
        apply(&mut session, LAYOUT, bytes);
        let now = board_of(&session).expect("it reads").expect("a layout");
        assert_eq!(now.holes.len(), 420);
        assert!(
            propose(&session, &Change::Offered).is_err(),
            "the same board again writes nothing"
        );

        apply(
            &mut session,
            CONTACTS,
            b"part,pin,socket\nR1,1,C6\n".to_vec(),
        );
        let refused =
            propose(&session, &Change::Remove("C6".to_owned())).expect_err("C6 holds a lead");
        assert!(refused.contains("C6 (R1.1)"), "{refused}");

        let (_, bytes) = propose(
            &session,
            &Change::Hole {
                name: "X1".to_owned(),
                group: "row 6 A-E".to_owned(),
                at: [-4 * PITCH, 0],
            },
        )
        .expect("a hole of the builder's own");
        apply(&mut session, LAYOUT, bytes);
        let board = Board::of(board_of(&session).expect("it reads").expect("a layout"));
        assert_eq!(
            reveal(&board, "C6").expect("C6").joined,
            ["A6", "B6", "C6", "D6", "E6", "X1"]
        );
        assert!(
            propose(
                &session,
                &Change::Hole {
                    name: "X2".to_owned(),
                    group: "row 7 A-E".to_owned(),
                    at: [0, 0],
                },
            )
            .is_err(),
            "two holes in one place are refused"
        );

        session.undo().expect("undo the hole");
        session.undo().expect("undo the lead");
        session.undo().expect("undo the offer");
        let back = board_of(&session).expect("it reads").expect("a layout");
        assert!(back.holes.is_empty());
    }
}
