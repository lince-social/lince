//! **Add board from sheet**: a KiCad board authored from the accepted sheet, as one proposal.
//!
//! The board is written through the ECAD edit codec, never assembled as text here: a blank board
//! with the chosen copper stack and outline, then one `PlaceLibraryFootprint` per symbol. That
//! change copies the library footprint whole (pads, graphics, the courtyard reserved in 09 and its
//! hidden properties) onto the planned face, and gives every pad the net the sheet gives its pin.
//! The codec reopens and compares what it wrote, so a footprint or a net it cannot write refuses
//! the proposal instead of being left out.
//!
//! The builder chooses the copper stack, the outline, any footprint other than the one a symbol
//! names, and where each footprint goes ([`BoardPlan`]). A chosen footprint is refused unless every
//! pin of the symbol still lands on a pad of it and every pad on a pin, and so is the footprint a
//! symbol names ([`local_part`]): a pad with no pin would otherwise reach the board with no net.
//! A plan typed as text ([`BoardPlan::typed`]) leaves placement to the starting row: front side,
//! unturned, in reference order, [`ROW_GAP`] apart across the middle of the outline, and a part
//! that does not fit is refused by name. The proposal is refused while the Custom dependency
//! review blocks adoption, naming each blocked item.
//!
//! **The sheet is the whole hierarchy.** Parts are the occurrences [`ProjectSheet::parts`] reads
//! from the root the `.kicad_pro` names down through every child sheet, each placed once with the
//! instance path KiCad cross-probes through. A pad's net is the projection's net of its pin
//! ([`ProjectSheet::project`]): a labelled group by its label, any other `Net-<group>`, the names
//! the board view gives them.
//!
//! **Every layout binding follows the new board in the same edit.** The board's footprints and
//! pads get fresh UUIDs, so a binding record (`assembly/bindings.json`, `assembly/bindings/`)
//! that named a footprint and pads of an earlier board would point at nothing. Each record bound
//! to a sheet symbol and pin is rebound to the footprint placed for that symbol and the pads
//! numbered as that pin ([`rebind`]); one that cannot be found keeps its sheet binding, loses
//! its layout fields and is reported by name, never left stale.
//!
//! Tracks and vias are not invented. Routing is the builder's next edit ([`Edit::Sheet`] with
//! `AddSegment` and `AddVia`), and the islands the routed copper actually forms are what the
//! board review compares against the sheet.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use lince_ecad::kicad::circuit::ProjectSheet;
use lince_ecad::kicad::component::local_part;
use lince_ecad::kicad::new_board::{self, ROW_GAP};
use lince_ecad::{MAX_COORD, Point};
use lince_ecad::kicad::edit::{Change, Edit as KicadEdit, Target};
use lince_ecad::kicad::footprint::{FootprintFile, Pad};
use lince_ecad::kicad::library_table::LibraryTable;
use lince_ecad::kicad::sexpr::{Atom, Node, Source};
use lince_ecad::kicad::sheet::{PinId, SheetFile};
use lince_ecad::kicad::board::BoardFile;
use lince_ecad::kicad::{BOARD_VERSION, Identities, Side};

use super::edit::{PendingEdit, Preview};
use super::{Session, Staged};
use crate::Error;
use crate::check::{Finding, Severity};
use crate::dependencies;
use crate::objects::{Discipline, ObjectKey, ObjectRef, directory};
use crate::session::{Change as FieldChange, Edit};

/// The most placements one proposal authors.
pub const MAX_PLACEMENTS: usize = 512;

/// Where one symbol's footprint goes on the new board.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlannedPlacement {
    /// The footprint anchor in board nanometres: x right, y down, as KiCad stores it.
    pub at: Point,
    /// The placement angle KiCad writes, in thousandths of a degree.
    pub rotation_mdeg: i32,
    /// The face it is mounted on. A back placement is mirrored onto the back as KiCad stores it.
    pub side: Side,
}

/// What becomes of a symbol the plan gives no placement.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unplaced {
    /// Refused by name: the builder places every part.
    Refuse,
    /// Laid in the starting row across the middle of the outline, front side, unturned, in
    /// reference order, [`ROW_GAP`] apart; a part that does not fit is refused by name.
    Row,
}

/// What a builder chooses when adding the board: the copper stack, the outline, the footprints
/// and where each one goes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BoardPlan {
    /// Copper layers from the front face down: `F.Cu`, any `In<n>.Cu`, then `B.Cu`.
    pub copper: Vec<String>,
    /// The rectangular outline's far corner in nanometres; the near corner is the origin.
    pub outline: Point,
    /// Each symbol's placement, by reference designator.
    pub placements: BTreeMap<String, PlannedPlacement>,
    /// A footprint other than the one the symbol names, by reference: `Nickname:Name`.
    pub footprints: BTreeMap<String, String>,
    /// What becomes of a symbol [`BoardPlan::placements`] does not name.
    pub unplaced: Unplaced,
}

impl BoardPlan {
    /// A two-layer board whose every part the builder places.
    pub fn two_sided(outline: Point) -> BoardPlan {
        BoardPlan {
            copper: vec!["F.Cu".to_owned(), "B.Cu".to_owned()],
            outline,
            placements: BTreeMap::new(),
            footprints: BTreeMap::new(),
            unplaced: Unplaced::Refuse,
        }
    }

    /// A plan from the typed fields of **Add board from sheet**: the stack (`2` or `4`, optionally
    /// followed by `layers`), the outline's width and height in mm, and `REF=Nickname:Name`
    /// footprint choices separated by commas (empty for none). Read by the ECAD plan reader, so
    /// the field rules are the board view's own. Every part starts in the row.
    pub fn typed(
        stack: &str,
        width: &str,
        height: &str,
        footprints: &str,
    ) -> Result<BoardPlan, Error> {
        let typed = new_board::BoardPlan::parse(stack, width, height, footprints).map_err(
            |reason| Error::Unsupported {
                what: "add board from sheet".to_owned(),
                reason,
            },
        )?;
        Ok(BoardPlan {
            copper: typed
                .stack
                .copper()
                .iter()
                .map(|layer| (*layer).to_owned())
                .collect(),
            outline: typed.outline,
            placements: BTreeMap::new(),
            footprints: typed.footprints,
            unplaced: Unplaced::Row,
        })
    }
}

/// The accepted KiCad project: its files by their name inside it, and its flattened sheets.
struct Accepted {
    files: BTreeMap<String, Vec<u8>>,
    sheet: ProjectSheet,
}

/// One symbol the board must carry: its identity, the footprint it names and its pad nets.
struct Wanted {
    reference: String,
    value: String,
    path: String,
    lib_id: String,
    /// The library footprint's whole `.kicad_mod` text, copied onto the board.
    text: String,
    pads: Vec<Pad>,
    nets: BTreeMap<String, String>,
}

impl Session {
    /// Add the board to the existing project from the accepted sheet, with a starting layout: a
    /// two-layer board with every footprint on the front in one row, left to right by reference.
    ///
    /// The layout is a proposal to edit, not a placement decision; [`Session::add_board_from_sheet_with`]
    /// takes the builder's own stack, outline and placements.
    pub fn add_board_from_sheet(&self) -> Result<Preview, Error> {
        let accepted = self.accepted_project()?;
        let references: BTreeSet<String> = accepted
            .sheet
            .parts()
            .map_err(|reason| Error::Unsupported {
                what: "add board from sheet".to_owned(),
                reason,
            })?
            .into_iter()
            .map(|part| part.reference)
            .collect();
        const PITCH: i64 = 10_000_000;
        const MARGIN: i64 = 5_000_000;
        let mut plan = BoardPlan::two_sided([
            2 * MARGIN + PITCH * (references.len().max(1) as i64),
            20_000_000,
        ]);
        for (index, reference) in references.into_iter().enumerate() {
            plan.placements.insert(
                reference,
                PlannedPlacement {
                    at: [MARGIN + PITCH * index as i64, MARGIN],
                    rotation_mdeg: 0,
                    side: Side::Front,
                },
            );
        }
        self.add_board_from_sheet_with(&plan)
    }

    /// Add the board to the existing project from the accepted sheet, as the builder planned it.
    ///
    /// The proposal stays editable until it is applied, and applying it is one guarded edit that
    /// adds `electronics/<sheet>.kicad_pcb` and nothing else: the bench contact map is retained as
    /// the earlier physical implementation, and a displaced lead stays visible after the board
    /// exists. Refused while the Custom dependency review blocks adoption (11, "After 09–10 and
    /// the Custom dependency review"), naming each blocked item.
    pub fn add_board_from_sheet_with(&self, plan: &BoardPlan) -> Result<Preview, Error> {
        let refuse = |reason: String| Error::Unsupported {
            what: "add board from sheet".to_owned(),
            reason,
        };
        if let Err(blocked) = self.verified_review().adoptable(dependencies::Phase::Custom) {
            let each: Vec<String> = blocked.iter().map(ToString::to_string).collect();
            return Err(refuse(format!(
                "the Custom dependency review blocks it: {}",
                each.join("; ")
            )));
        }
        crate::acceptance::campaign::component::supplier::custom(self).map_err(&refuse)?;
        let accepted = self.accepted_project()?;
        if self.first_under("electronics/", ".kicad_pcb").is_some() {
            return Err(refuse("this revision already carries a board".to_owned()));
        }
        let prefix = directory(Discipline::Electronics);
        // The root sheet's stem, so KiCad opens the board with the project.
        let root = accepted.sheet.root();
        let sheet_path = format!("{prefix}{root}");
        let board_name = format!("{}.kicad_pcb", root.trim_end_matches(".kicad_sch"));
        let board_path = format!("{prefix}{board_name}");
        let wanted = self.wanted_placements(&accepted, plan)?;
        let placements = resolve_placements(plan, &wanted)?;
        let mut ids = Identities::fresh();

        // 1. The blank board: the stack and the outline.
        let blank = blank_board(plan, &mut ids)?;
        let mut files = BTreeMap::from([(
            board_name.clone(),
            Source::parse(&board_name, blank.as_bytes()).map_err(refuse)?,
        )]);

        // 2. One placement per symbol: the library footprint copied whole (pads, graphics,
        // courtyard and hidden properties), on the planned face, each pad with its sheet net.
        let adds: Vec<KicadEdit> = wanted
            .iter()
            .map(|one| {
                let at = placements[&one.reference];
                KicadEdit {
                    file: board_name.clone(),
                    target: Target::Root,
                    change: Change::PlaceLibraryFootprint {
                        text: one.text.clone(),
                        lib_id: one.lib_id.clone(),
                        uuid: ids.next(),
                        at: at.at,
                        rotation_mdeg: at.rotation_mdeg,
                        side: at.side,
                        path: Some(one.path.clone()),
                        reference: one.reference.clone(),
                        value: one.value.clone(),
                        nets: one.nets.clone(),
                    },
                }
            })
            .collect();
        // A sheet with nothing to place yet still gets its board: the stack and the outline.
        let bytes = if adds.is_empty() {
            blank.into_bytes()
        } else {
            let staged = lince_ecad::kicad::edit::apply(&mut files, &adds).map_err(refuse)?;
            staged
                .bytes
                .get(&board_name)
                .cloned()
                .ok_or_else(|| refuse("the codec staged no board".to_owned()))?
        };

        // 3. Every layout binding, rebound to the new footprints and pads in this same edit.
        let (records, held) = crate::bindings::project_records(&self.staged)?;
        let placed = BoardFile::parse(&board_name, &bytes).map_err(refuse)?;
        let mut rebound: BTreeMap<String, Staged> = BTreeMap::new();
        let mut lost: Vec<Finding> = Vec::new();
        for record in records.records() {
            let Some(path) = held.get(&record.key()) else {
                continue;
            };
            let next = match rebind(&placed, &board_name, record) {
                Ok(Some(next)) => next,
                Ok(None) => continue,
                Err(why) => {
                    lost.push(Finding::plain(
                        "board.binding.lost",
                        Severity::Warning,
                        vec![ObjectRef::source(&self.project, path)?],
                        &format!(
                            "{}.{}: {why}; its board fields are cleared, so bind it to a pad of \
                             {board_name} explicitly",
                            record.occurrence, record.port
                        ),
                    ));
                    let mut cleared = record.clone();
                    cleared.board = None;
                    cleared.footprint_uuid = None;
                    cleared.pad_uuids.clear();
                    cleared
                }
            };
            if next != *record {
                let role = self.registry.role_of(path);
                rebound.insert(path.clone(), Staged::new(next.write(), role));
            }
        }

        let mut findings = self.check(None)?.findings;
        findings.extend(lost);
        if let Some(contacts) = self.first_under("bench/", "contacts.csv") {
            findings.push(Finding::plain(
                "board.bench-map.passed",
                Severity::Note,
                Vec::new(),
                &format!("{contacts} is retained as the earlier physical implementation"),
            ));
        }
        let mut targets = vec![
            ObjectRef::source(&self.project, &sheet_path)?,
            ObjectRef::new(
                self.project.clone(),
                Vec::new(),
                Discipline::Electronics,
                ObjectKey::Source {
                    path: board_path.clone(),
                },
            )?,
        ];
        for path in rebound.keys() {
            targets.push(ObjectRef::source(&self.project, path)?);
        }
        let role = self.registry.role_of(&board_path);
        // Every binding file this edit rewrites must still be the one the preview read.
        let read_bindings: BTreeMap<String, String> = rebound
            .keys()
            .filter_map(|path| {
                self.staged
                    .get(path)
                    .map(|staged| (path.clone(), staged.digest.clone()))
            })
            .collect();
        let mut bytes = BTreeMap::from([(board_path.clone(), Staged::new(bytes, role))]);
        bytes.extend(rebound);
        let sources: Vec<String> = bytes.keys().cloned().collect();
        let stale = self.stale_after(&bytes, &[]);
        let token = self.next_token.get();
        self.next_token.set(token + 1);
        self.pending.borrow_mut().insert(
            token,
            PendingEdit {
                snapshot: super::revision_of(&self.project, &self.entry, &self.staged),
                edit: Edit::Batch(adds.into_iter().map(Edit::Sheet).collect()),
                scene: Vec::new(),
                generation: self.generation,
                bytes,
                retired: Vec::new(),
                // Every sheet the board was derived from must still be the one the preview read.
                base: self
                    .staged
                    .iter()
                    .filter(|(path, _)| path.starts_with(prefix) && path.ends_with(".kicad_sch"))
                    .map(|(path, staged)| (path.clone(), staged.digest.clone()))
                    .chain(read_bindings)
                    .collect(),
                targets: targets.clone(),
                stale: stale.clone(),
            },
        );
        Ok(Preview {
            base: self.base.clone(),
            generation: self.generation,
            token,
            changes: targets
                .iter()
                .map(|object| FieldChange {
                    object: object.clone(),
                    field: "board",
                    from: None,
                    to: None,
                })
                .collect(),
            targets,
            sources,
            stale,
            findings,
            conflicts: Vec::new(),
        })
    }

    /// The accepted KiCad project: its files by their name inside it, and its sheets read and
    /// flattened from the root the `.kicad_pro` names, every child sheet included.
    fn accepted_project(&self) -> Result<Accepted, Error> {
        let refuse = |reason: String| Error::Unsupported {
            what: "add board from sheet".to_owned(),
            reason,
        };
        let prefix = directory(Discipline::Electronics);
        let files: BTreeMap<String, Vec<u8>> = self
            .staged
            .iter()
            .filter_map(|(path, staged)| {
                path.strip_prefix(prefix)
                    .map(|name| (name.to_owned(), staged.bytes.clone()))
            })
            .collect();
        if !files.keys().any(|name| name.ends_with(".kicad_sch")) {
            return Err(refuse(
                "this revision has no accepted sheet to start from".to_owned(),
            ));
        }
        let sheet = ProjectSheet::read(&files).map_err(refuse)?;
        Ok(Accepted { files, sheet })
    }

    /// Every symbol the board must carry, with the pads of its footprint (the plan's choice, else
    /// the one the symbol names) and the net of each pin, refusing by name a symbol with no
    /// placement the plan requires, no footprint, a footprint this snapshot does not hold, or a
    /// footprint some pin of the symbol does not land on or some pad of which no pin reaches.
    fn wanted_placements(
        &self,
        accepted: &Accepted,
        plan: &BoardPlan,
    ) -> Result<Vec<Wanted>, Error> {
        let refuse = |reason: String| Error::Unsupported {
            what: "add board from sheet".to_owned(),
            reason,
        };
        let Accepted { files, sheet } = accepted;
        let parts = sheet.parts().map_err(refuse)?;
        if parts.len() > MAX_PLACEMENTS {
            return Err(refuse(format!(
                "the sheet holds more than {MAX_PLACEMENTS} parts to place"
            )));
        }
        // Each sheet terminal's net, named as the board view names it: the projection's net of
        // the terminal, a labelled group by its label and any other by `Net-<group>`. Every
        // symbol pin of a terminal takes its net, so a pad landed through a stacked pin carries
        // the net of the function it joins.
        let mut net_of: BTreeMap<PinId, String> = BTreeMap::new();
        if !parts.is_empty() {
            let projection = sheet.project(files, 1).map_err(refuse)?;
            let mut named = BTreeMap::new();
            for net in projection.document.design().nets.values() {
                for pin in &net.pins {
                    named.insert(*pin, net.name.clone());
                }
            }
            for (sheet_pin, pin) in &projection.pins {
                if let Some(name) = named.get(pin) {
                    net_of.insert(sheet_pin.clone(), name.clone());
                }
            }
        }
        // Each placed symbol's value, by its UUID, from whichever sheet holds it.
        let mut values: BTreeMap<String, String> = BTreeMap::new();
        for (name, bytes) in files.iter().filter(|(n, _)| n.ends_with(".kicad_sch")) {
            let parsed = SheetFile::parse(name, bytes).map_err(refuse)?;
            for symbol in parsed.symbols() {
                values.insert(symbol.uuid.clone(), symbol.value.clone());
            }
        }
        let prefix = directory(Discipline::Electronics);
        let table = match files.get("fp-lib-table") {
            Some(bytes) => Some(LibraryTable::parse("fp-lib-table", bytes).map_err(refuse)?),
            None => None,
        };
        let mut seen = BTreeSet::new();
        let mut wanted = Vec::new();
        for part in parts {
            let reference = &part.reference;
            if !seen.insert(reference.clone()) {
                return Err(refuse(format!(
                    "{reference} names two parts of the sheet; annotate it before adding its board"
                )));
            }
            if plan.unplaced == Unplaced::Refuse && !plan.placements.contains_key(reference) {
                return Err(refuse(format!(
                    "the plan places no footprint for {reference}"
                )));
            }
            let lib_id = plan
                .footprints
                .get(reference)
                .cloned()
                .unwrap_or_else(|| part.footprint.clone());
            // Every pin lands on a pad of the footprint and every pad on a pin.
            local_part(files, &part.symbol, &lib_id)
                .map_err(|why| refuse(format!("{reference} cannot take {lib_id}: {why}")))?;
            let (nickname, name) = lib_id.split_once(':').ok_or_else(|| {
                refuse(format!(
                    "{reference} names footprint {lib_id:?} without a library"
                ))
            })?;
            let table = table.as_ref().ok_or_else(|| {
                refuse(format!(
                    "{reference} needs {lib_id}, and this revision has no fp-lib-table"
                ))
            })?;
            let entry = table.entry(nickname).ok_or_else(|| {
                refuse(format!(
                    "{reference} needs library {nickname}, which the fp-lib-table does not list"
                ))
            })?;
            let folder = table
                .resolve(entry, Path::new(prefix.trim_end_matches('/')))
                .map_err(refuse)?;
            let file = format!("{}/{name}.kicad_mod", folder.to_string_lossy());
            let bytes = &self
                .staged
                .get(&file)
                .ok_or_else(|| {
                    refuse(format!(
                        "{reference} needs {file}, which this revision does not carry"
                    ))
                })?
                .bytes;
            let footprint = FootprintFile::parse(&file, bytes).map_err(refuse)?;
            let text = String::from_utf8(bytes.clone())
                .map_err(|_| refuse(format!("{file} is not UTF-8 text")))?;
            let pads: Vec<Pad> = footprint.footprint().pads.clone();
            // The pin with the pad's number: the footprint's pad numbers are the symbol's pin
            // numbers, which is the mapping KiCad itself uses.
            let nets = pads
                .iter()
                .filter_map(|pad| {
                    let net = net_of.get(part.pins.get(&pad.number)?)?;
                    Some((pad.number.clone(), net.clone()))
                })
                .collect();
            let value = part
                .pins
                .values()
                .next()
                .and_then(|pin| values.get(&pin.symbol))
                .cloned()
                .unwrap_or_default();
            wanted.push(Wanted {
                reference: reference.clone(),
                value,
                path: part.path.clone(),
                lib_id,
                text,
                pads,
                nets,
            });
        }
        if let Some(extra) = plan
            .placements
            .keys()
            .find(|reference| !seen.contains(*reference))
        {
            return Err(refuse(format!(
                "the plan places {extra}, which the sheet does not carry"
            )));
        }
        if let Some(extra) = plan
            .footprints
            .keys()
            .find(|reference| !seen.contains(*reference))
        {
            return Err(refuse(format!(
                "the sheet has no part {extra} to give a footprint"
            )));
        }
        Ok(wanted)
    }
}

/// Where every wanted part goes: the plan's placement, else the starting row. The row runs across
/// the middle of the outline from its left edge, front side, unturned, in reference order, each
/// footprint's lands [`ROW_GAP`] from the last and from the outline; a part that does not fit is
/// refused by name.
fn resolve_placements(
    plan: &BoardPlan,
    wanted: &[Wanted],
) -> Result<BTreeMap<String, PlannedPlacement>, Error> {
    let refuse = |reason: String| Error::Unsupported {
        what: "add board from sheet".to_owned(),
        reason,
    };
    let [width, height] = plan.outline;
    let mut by_reference: Vec<&Wanted> = wanted.iter().collect();
    by_reference.sort_by(|a, b| a.reference.cmp(&b.reference));
    let mut out = BTreeMap::new();
    let mut cursor = ROW_GAP;
    for one in by_reference {
        if let Some(planned) = plan.placements.get(&one.reference) {
            out.insert(one.reference.clone(), *planned);
            continue;
        }
        let [lo, hi] = extent(&one.pads).ok_or_else(|| {
            refuse(format!(
                "{}: {} has no pads a row can be laid from",
                one.reference, one.lib_id
            ))
        })?;
        let at = [cursor - lo[0], height / 2 - (lo[1] + hi[1]) / 2];
        if at[0] + hi[0] > width - ROW_GAP || at[1] + lo[1] < 0 || at[1] + hi[1] > height {
            return Err(refuse(format!(
                "{} does not fit the {} × {} mm outline after the parts before it; widen the \
                 outline",
                one.reference,
                lince_ecad::kicad::nm_to_mm(width),
                lince_ecad::kicad::nm_to_mm(height)
            )));
        }
        cursor = at[0] + hi[0] + ROW_GAP;
        out.insert(
            one.reference.clone(),
            PlannedPlacement {
                at,
                rotation_mdeg: 0,
                side: Side::Front,
            },
        );
    }
    Ok(out)
}

/// The lands' bounding box in footprint coordinates, `[min, max]`: each pad reaches half its
/// larger side from its centre. `None` for a footprint with no pads or one beyond the board's
/// coordinate range.
fn extent(pads: &[Pad]) -> Option<[Point; 2]> {
    let mut out: Option<[Point; 2]> = None;
    for pad in pads {
        let reach = pad.size[0].max(pad.size[1]) / 2;
        let lo = [pad.at[0] - reach, pad.at[1] - reach];
        let hi = [pad.at[0] + reach, pad.at[1] + reach];
        if lo.iter().chain(&hi).any(|v| v.abs() > MAX_COORD / 4) {
            return None;
        }
        out = Some(match out {
            None => [lo, hi],
            Some([a, b]) => [
                [a[0].min(lo[0]), a[1].min(lo[1])],
                [b[0].max(hi[0]), b[1].max(hi[1])],
            ],
        });
    }
    out
}

/// A board with the planned copper stack, the usual technical layers and a rectangular outline,
/// and nothing placed on it.
fn blank_board(plan: &BoardPlan, ids: &mut Identities) -> Result<String, Error> {
    let refuse = |reason: String| Error::Unsupported {
        what: "add board from sheet".to_owned(),
        reason,
    };
    let copper = &plan.copper;
    let inner = copper.len().saturating_sub(2);
    let well_formed = copper.len() >= 2
        && copper.first().is_some_and(|l| l == "F.Cu")
        && copper.last().is_some_and(|l| l == "B.Cu")
        && copper[1..copper.len() - 1]
            .iter()
            .enumerate()
            .all(|(k, l)| *l == format!("In{}.Cu", k + 1));
    if !well_formed || inner > 30 {
        return Err(refuse(format!(
            "the copper stack {copper:?} is not F.Cu, In1.Cu .. In30.Cu in order, then B.Cu"
        )));
    }
    if plan.outline[0] <= 0 || plan.outline[1] <= 0 {
        return Err(refuse(format!(
            "the outline {:?} has no area",
            plan.outline
        )));
    }
    let text = |s: &str| Node::Atom(Atom::string(s));
    let sym = |s: &str| Node::Atom(Atom::symbol(s));
    let num = |n: i64| Node::Atom(Atom::number(n.to_string()));
    let mm = |nm: i64| Node::Atom(Atom::number(lince_ecad::kicad::nm_to_mm(nm)));
    // KiCad numbers F.Cu 0, B.Cu 2 and In<n>.Cu 2 + 2n; the technical layers keep their numbers.
    let mut layers = vec![Node::List(vec![num(0), text("F.Cu"), sym("signal")])];
    for k in 1..=inner {
        layers.push(Node::List(vec![
            num(2 + 2 * k as i64),
            text(&format!("In{k}.Cu")),
            sym("signal"),
        ]));
    }
    layers.push(Node::List(vec![num(2), text("B.Cu"), sym("signal")]));
    for (number, name) in [
        (13, "F.Paste"),
        (15, "B.Paste"),
        (5, "F.SilkS"),
        (7, "B.SilkS"),
        (1, "F.Mask"),
        (3, "B.Mask"),
        (25, "Edge.Cuts"),
        (31, "F.CrtYd"),
        (29, "B.CrtYd"),
        (35, "F.Fab"),
        (33, "B.Fab"),
    ] {
        layers.push(Node::List(vec![num(number), text(name), sym("user")]));
    }
    let board = Node::list(
        "kicad_pcb",
        vec![
            Node::list("version", vec![num(i64::from(BOARD_VERSION))]),
            Node::list("generator", vec![text("lince")]),
            Node::list(
                "general",
                vec![Node::list(
                    "thickness",
                    vec![Node::Atom(Atom::number("1.6"))],
                )],
            ),
            Node::list("paper", vec![text("A4")]),
            Node::list("layers", layers),
            Node::list(
                "setup",
                vec![Node::list("pad_to_mask_clearance", vec![num(0)])],
            ),
            Node::list(
                "gr_rect",
                vec![
                    Node::list("start", vec![num(0), num(0)]),
                    Node::list("end", vec![mm(plan.outline[0]), mm(plan.outline[1])]),
                    Node::list(
                        "stroke",
                        vec![
                            Node::list("width", vec![Node::Atom(Atom::number("0.05"))]),
                            Node::list("type", vec![sym("default")]),
                        ],
                    ),
                    Node::list("fill", vec![sym("no")]),
                    Node::list("layer", vec![text("Edge.Cuts")]),
                    Node::list("uuid", vec![text(&ids.next())]),
                ],
            ),
        ],
    );
    let mut out = lince_ecad::kicad::sexpr::write(&board);
    if !out.ends_with('\n') {
        out.push('\n');
    }
    Ok(out)
}

/// `record` bound to the footprint `board` places for its sheet symbol and to the pads numbered
/// as its pin: `Ok(None)` for a record with no sheet binding and no layout fields (nothing to
/// follow), `Err` with why for one whose symbol or pin the board does not carry.
///
/// The footprint is the one whose instance path is the record's sheet path and symbol, else the
/// only footprint placed for that symbol UUID: the flattened root sheet is `/`, while a record
/// written against KiCad's instance path names the root sheet's own UUID. Several placements of
/// one symbol, none at the record's path, are ambiguous and reported, never guessed.
fn rebind(
    board: &BoardFile,
    board_name: &str,
    record: &crate::bindings::Binding,
) -> Result<Option<crate::bindings::Binding>, String> {
    let (Some(sheet_path), Some(symbol), Some(pin)) =
        (&record.sheet_path, &record.symbol_uuid, &record.pin)
    else {
        return if record.board.is_some()
            || record.footprint_uuid.is_some()
            || !record.pad_uuids.is_empty()
        {
            Err("it names no sheet symbol and pin to find on the new board".to_owned())
        } else {
            Ok(None)
        };
    };
    let exact = format!("{}/{symbol}", sheet_path.trim_end_matches('/'));
    let candidates: Vec<_> = board
        .placements()
        .iter()
        .filter(|placed| {
            placed
                .path
                .as_deref()
                .and_then(|path| path.rsplit('/').next())
                == Some(symbol.as_str())
        })
        .collect();
    let placed = match candidates
        .iter()
        .find(|placed| placed.path.as_deref() == Some(exact.as_str()))
    {
        Some(one) => *one,
        None => match candidates.as_slice() {
            [one] => *one,
            [] => return Err(format!("symbol {symbol} has no footprint on {board_name}")),
            many => {
                return Err(format!(
                    "symbol {symbol} is placed {} times on {board_name} and none at {sheet_path}",
                    many.len()
                ));
            }
        },
    };
    let mut pads = Vec::new();
    for pad in placed.footprint.pads.iter().filter(|pad| pad.number == *pin) {
        let uuid = pad.uuid.clone().ok_or_else(|| {
            format!(
                "pad {pin} of footprint {} on {board_name} has no UUID",
                placed.uuid
            )
        })?;
        if !pads.contains(&uuid) {
            pads.push(uuid);
        }
    }
    if pads.is_empty() {
        return Err(format!(
            "footprint {} on {board_name} has no pad {pin} for symbol {symbol}",
            placed.uuid
        ));
    }
    let mut next = record.clone();
    next.board = Some(board_name.to_owned());
    next.footprint_uuid = Some(placed.uuid.clone());
    next.pad_uuids = pads;
    Ok(Some(next))
}
