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

pub const MAX_PLACEMENTS: usize = 512;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlannedPlacement {
    pub at: Point,
    pub rotation_mdeg: i32,
    pub side: Side,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unplaced {
    Refuse,
    Row,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BoardPlan {
    pub copper: Vec<String>,
    pub outline: Point,
    pub placements: BTreeMap<String, PlannedPlacement>,
    pub footprints: BTreeMap<String, String>,
    pub unplaced: Unplaced,
}

impl BoardPlan {
    pub fn two_sided(outline: Point) -> BoardPlan {
        BoardPlan {
            copper: vec!["F.Cu".to_owned(), "B.Cu".to_owned()],
            outline,
            placements: BTreeMap::new(),
            footprints: BTreeMap::new(),
            unplaced: Unplaced::Refuse,
        }
    }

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

struct Accepted {
    files: BTreeMap<String, Vec<u8>>,
    sheet: ProjectSheet,
}

struct Wanted {
    reference: String,
    value: String,
    path: String,
    lib_id: String,
    text: String,
    pads: Vec<Pad>,
    nets: BTreeMap<String, String>,
}

impl Session {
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
        let root = accepted.sheet.root();
        let sheet_path = format!("{prefix}{root}");
        let board_name = format!("{}.kicad_pcb", root.trim_end_matches(".kicad_sch"));
        let board_path = format!("{prefix}{board_name}");
        let wanted = self.wanted_placements(&accepted, plan)?;
        let placements = resolve_placements(plan, &wanted)?;
        let mut ids = Identities::fresh();

        let blank = blank_board(plan, &mut ids)?;
        let mut files = BTreeMap::from([(
            board_name.clone(),
            Source::parse(&board_name, blank.as_bytes()).map_err(refuse)?,
        )]);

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
                snapshot: self.preview_revision().clone(),
                edit: Edit::Batch(adds.into_iter().map(Edit::Sheet).collect()),
                scene: Vec::new(),
                generation: self.generation,
                bytes,
                retired: Vec::new(),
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
