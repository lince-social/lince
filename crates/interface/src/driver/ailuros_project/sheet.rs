//! The sheet tools: place, connect, label, jumper and continuity over the session's own sheet and
//! bench, open side by side on one design (10, "After 09, open **Sheet** and **Protoboard** on the
//! same design").
//!
//! **Sheet edits go through the KiCad writer; physical edits through `bench/`.** `Place symbol`
//! places a symbol of the project's own library (`Ailuros:<name>`, where 09 keeps a part) on the
//! root sheet; the codec copies its definition into the sheet and writes its footprint.
//! `Rename reference` renames the selected symbol (a terminal of it selected) to the `New
//! reference`; its rows of `bench/contacts.csv` are renamed in the same edit, by symbol identity.
//! `Rotate symbol` turns the selected symbol a quarter turn about its anchor, `Copy symbol` places
//! the same library symbol beside it with a fresh identity and the lowest free reference, and
//! `Delete symbol` removes it, its wires and contact rows kept so what it joined shows open.
//! `Sheet elements` counts what the root sheet draws by kind: wires, buses, junctions, crossings
//! with no junction (which join nothing), labels by kind, pins marked open and dangling ends.
//! `Sheet wire` shows the numbered wire's two endpoints and its net, as the exact terminals each
//! side keeps if it is removed; `Join preview` names the terminals `Connect` would put on one net
//! before anything is drawn; `Reroute wire` replaces a wire with two through a `Via point`, refused
//! unless every terminal keeps exactly its net.
//! `Connect` draws a wire between two terminals' pin anchors and `Label net` puts a global label
//! on one terminal's anchor, so the label joins that terminal. `Place jumper` defines a jumper and
//! occupies both of its contacts. Each is one guarded journal edit, undone as one.
//!
//! **The `Sheet` group itself is the mounted `crate::driver::named_nets::view`**, which owns
//! `Contact`, `Compare wiring`, `Selected object`, `Terminal groups` and `Check findings`. The
//! contact a jumper starts at is that view's one shared selection.
//!
//! **Two answers for one terminal.** `Select sheet terminal` (or a terminal or contact selected
//! anywhere in the session) shows its *intended net*, the sheet's group, in `Intended net`, and
//! its *actual strip*, the bench's conductive group, in `Actual strip`, each with the holes the
//! Protoboard marks for it ([`super::circuit::highlight`]). They are never merged.
//!
//! **An observation is not an edit.** `Check continuity` compares the two graphs by terminal
//! identity ([`super::circuit::Circuit::comparison_text`]) and records what it saw in `Sheet
//! observation`. It writes nothing: a lead on the wrong strip stays where the builder put it.
//!
//! **A sheet proposed from the bench** (10, "Propose a sheet from a partly wired board with one
//! isolated pin"). `Proposed sheet` previews, as the session moves, the wires that would join on
//! the sheet every group the board joins, and names each terminal the board leaves alone as the
//! open connection. `Accept proposed sheet` writes those wires as one edit ([`accept`]); the open
//! terminal is never wired or marked, so it stays unresolved and the project still saves. Undo
//! takes the acceptance back whole; the placements, the jumpers and the isolated lead live in the
//! sheet's symbols and in `bench/`, which the acceptance never touches.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use std::sync::Arc;

use lince_ailuros_project::bench::{Command, JumperDoc, propose_sheet};
use lince_ailuros_project::objects::{ObjectKey, ObjectRef};
use lince_ailuros_project::session::{Edit, Session};
use lince_content::reactive::RtExt;
use lince_content::rows::NodeIdx;
use lince_content::style::{LayoutStyle, Sizing};
use lince_content::world::World;
use lince_controls::look;
use lince_ecad::kicad::circuit::ProjectSheet;
use lince_ecad::kicad::edit::{self as kicad_edit, Change, Target};
use lince_ecad::kicad::sheet::{LabelKind, PinId, SheetFile};
use lince_ecad::kicad::sexpr::Source;
use lince_ecad::Point;
use lince_ecad::kicad::{Identities, mm_to_nm};

use super::circuit::{self, Circuit};
use super::{Castle, caption, group};

mod hierarchy;

const ELECTRONICS: &str = "electronics/";

/// A jumper's identity, derived from the two holes it joins, so moving a jumper keeps its identity
/// and placing the same jumper twice is the same jumper. Never zero: a nil id identifies nothing.
fn jumper_id(from: &str, to: &str) -> u64 {
    let mut id: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in from.bytes().chain(b"-".iter().copied()).chain(to.bytes()) {
        id ^= u64::from(byte);
        id = id.wrapping_mul(0x0000_0100_0000_01b3);
    }
    id | 1
}

/// What the sheet tools keep for one session: the last continuity observation alone. Everything
/// else is read from the session each time.
pub(crate) struct Sheet {
    observed: RefCell<Option<String>>,
}

impl Sheet {
    pub(crate) fn new() -> Sheet {
        Sheet {
            observed: RefCell::default(),
        }
    }
}

/// The root sheet's file name and its parsed file.
fn root(session: &Session) -> Result<(String, SheetFile), String> {
    let sheet = circuit::sheet(session)?;
    let name = sheet.root().to_owned();
    let bytes = session
        .bytes_of(&format!("{ELECTRONICS}{name}"))
        .ok_or_else(|| format!("the root sheet {name} is not in the project"))?;
    let file = SheetFile::parse(&name, bytes)?;
    Ok((name, file))
}

/// `REF.PIN`, split.
fn terminal_name(text: &str) -> Result<(&str, &str), String> {
    text.trim()
        .split_once('.')
        .filter(|(reference, pin)| !reference.is_empty() && !pin.is_empty())
        .ok_or_else(|| format!("{text:?} is not a terminal: write it as REF.PIN, such as R1.2"))
}

/// The edit that places `lib_id` as `reference` at `at` on the root sheet.
pub(crate) fn place(
    session: &Session,
    lib_id: &str,
    reference: &str,
    value: &str,
    at: [i64; 2],
    ids: &mut Identities,
) -> Result<kicad_edit::Edit, String> {
    let project = circuit::sheet(session)?;
    let name = project.root().to_owned();
    if lib_id.split_once(':').is_none_or(|(n, s)| n.is_empty() || s.is_empty()) {
        return Err(format!("{lib_id:?} is not a library symbol: write it as Library:Name"));
    }
    if reference.trim().is_empty() || value.trim().is_empty() {
        return Err("a placed symbol needs a reference designator and a value".to_owned());
    }
    if project.references().contains(reference) {
        return Err(format!("{name} already places {reference}; choose another reference"));
    }
    Ok(kicad_edit::Edit {
        file: name,
        target: Target::Root,
        change: Change::AddSymbol {
            lib_id: lib_id.to_owned(),
            footprint: None,
            reference: reference.to_owned(),
            value: value.to_owned(),
            at,
            rotation_mdeg: 0,
            unit: 1,
            uuid: ids.next(),
        },
    })
}

/// The edit that renames the symbol `selected` names (a terminal of it, as `Select sheet
/// terminal` or any view selects one) to `reference`, in whichever sheet file draws it, and the
/// reference it had. The codec renames its `Reference` field and every instance's reference
/// together ([`Change::RenameReference`]); the session renames its rows of `bench/contacts.csv`
/// in the same edit.
pub(crate) fn rename(
    session: &Session,
    selected: Option<&ObjectKey>,
    reference: &str,
) -> Result<(kicad_edit::Edit, String), String> {
    let (file, _, symbol) = selected_symbol(session,selected)?;
    let reference = reference.trim();
    if reference.is_empty() {
        return Err("give the New reference, such as R5".to_owned());
    }
    if symbol.reference != reference && circuit::sheet(session)?.references().contains(reference) {
        return Err(format!("The project already places {reference}; choose another reference"));
    }
    let edit = kicad_edit::Edit {
        file,
        target: Target::Symbol { uuid: symbol.uuid },
        change: Change::RenameReference { reference: reference.to_owned() },
    };
    Ok((edit, symbol.reference))
}

/// The selected symbol (a terminal of it selected) in whichever sheet file draws it.
fn selected_symbol(
    session: &Session,
    selected: Option<&ObjectKey>,
) -> Result<(String, SheetFile, lince_ecad::kicad::sheet::SymbolInstance), String> {
    let Some(ObjectKey::SheetPin { sheet_path, symbol, pin }) = selected else {
        return Err(
            "select the symbol first: one of its terminals, with Select sheet terminal".to_owned(),
        );
    };
    let drawing = circuit::sheet(session)?;
    let terminal = lince_ecad::kicad::sheet::PinId {
        path: sheet_path.clone(), symbol: symbol.clone(), number: pin.clone()
    };
    let sheet = drawing.drawing(&terminal).ok_or("This instance no longer holds the selected terminal")?;
    let name = sheet.source().file();
    if drawing.placements_of(name, symbol) > 1 {
        return Err(format!("{name} is shared. Fork this sheet before editing just this occurrence."));
    }
    let mut placed = sheet.symbol_by_uuid(symbol).ok_or("The selected symbol has left the sheet")?.clone();
    if let Some(reference) = drawing.placed_pin(&terminal).and_then(|id| drawing.reference(id)) {
        placed.reference = reference;
    }
    Ok((name.to_owned(), sheet.clone(), placed))
}

/// The edit that turns the selected symbol a quarter turn counter-clockwise about its anchor, the
/// only turns the sheet format allows. Its wires stay where they are, as KiCad leaves them: a pin
/// that moves off its wire is shown dangling by the sheet's own checks.
pub(crate) fn rotate(
    session: &Session,
    selected: Option<&ObjectKey>,
) -> Result<(kicad_edit::Edit, String), String> {
    let (file, _, symbol) = selected_symbol(session, selected)?;
    let turned = (symbol.rotation_mdeg + 90_000).rem_euclid(360_000);
    Ok((
        kicad_edit::Edit {
            file,
            target: Target::Symbol { uuid: symbol.uuid },
            change: Change::MovePlacement {
                to: symbol.at,
                rotation_mdeg: turned,
            },
        },
        format!("Rotate {} to {} degrees", symbol.reference, turned / 1000),
    ))
}

/// The edit that removes the selected symbol from its sheet. Its wires and labels stay, so what
/// it joined is shown open; its rows of `bench/contacts.csv` keep their labels
/// (`bench::follow_renames`), so a lead still on the protoboard is reported, never dropped.
pub(crate) fn delete(
    session: &Session,
    selected: Option<&ObjectKey>,
) -> Result<(kicad_edit::Edit, String), String> {
    let (file, _, symbol) = selected_symbol(session, selected)?;
    Ok((
        kicad_edit::Edit {
            file,
            target: Target::Symbol { uuid: symbol.uuid },
            change: Change::RemoveSymbol,
        },
        format!("Delete {}", symbol.reference),
    ))
}

/// The first unused designator across the project. R1 copies to
/// the lowest free R<n>.
fn free_reference(project: &ProjectSheet, reference: &str) -> String {
    let prefix: String = reference.chars().take_while(|c| !c.is_ascii_digit()).collect();
    let taken = project.references();
    (1..)
        .map(|n| format!("{prefix}{n}"))
        .find(|candidate| !taken.contains(candidate.as_str()))
        .unwrap_or_else(|| format!("{prefix}?"))
}

/// The edit that copies the selected symbol: the same library symbol, value, unit and turn,
/// 5.08 mm to its right, with a fresh identity and the lowest free reference of its letters. The
/// copy is a new part with no wires; nothing it is copied from changes.
pub(crate) fn copy(
    session: &Session,
    selected: Option<&ObjectKey>,
    ids: &mut Identities,
) -> Result<(kicad_edit::Edit, String), String> {
    let (name, _, symbol) = selected_symbol(session, selected)?;
    let reference = free_reference(&circuit::sheet(session)?, &symbol.reference);
    let unit = u8::try_from(symbol.unit)
        .map_err(|_| format!("{} is unit {}, past what a copy places", symbol.reference, symbol.unit))?;
    let said = format!("Copy {} as {reference}", symbol.reference);
    Ok((
        kicad_edit::Edit {
            file: name,
            target: Target::Root,
            change: Change::AddSymbol {
                lib_id: symbol.lib_id,
                footprint: symbol.footprint,
                reference,
                value: symbol.value,
                at: [symbol.at[0] + 5_080_000, symbol.at[1]],
                rotation_mdeg: symbol.rotation_mdeg,
                unit,
                uuid: ids.next(),
            },
        },
        said,
    ))
}

/// Sheet nanometres as millimetres for a reader.
fn mm(nm: i64) -> String {
    let text = format!("{:.3}", nm as f64 / 1e6);
    text.trim_end_matches('0').trim_end_matches('.').to_owned()
}

/// The groups of `file`, each as the set of its terminals; a terminal on nothing, dangling or
/// marked open, is a group of its own, so joining or splitting it shows.
fn partition(file: &SheetFile) -> Result<BTreeSet<BTreeSet<PinId>>, String> {
    let graph = file.graph()?;
    let alone = graph.dangling.iter().chain(&graph.open).map(|pin| BTreeSet::from([pin.clone()]));
    Ok(graph.groups.into_iter().chain(alone).collect())
}

/// A group as a person reads it: `R1.2, R2.1`.
fn named(file: &SheetFile, group: &BTreeSet<PinId>) -> String {
    let mut names: Vec<String> = group.iter().map(|pin| file.display(pin)).collect();
    names.sort();
    names.join(", ")
}

/// Wire `number` (from 1, in file order) of the root sheet.
fn wire_numbered(file: &SheetFile, number: &str) -> Result<lince_ecad::kicad::sheet::WireSeg, String> {
    let n: usize = number
        .trim()
        .parse()
        .map_err(|_| format!("{number:?} is not a wire number; Sheet wires numbers them from 1"))?;
    n.checked_sub(1)
        .and_then(|i| file.wires().get(i))
        .cloned()
        .ok_or_else(|| format!("the root sheet has no wire {n}; it has {}", file.wires().len()))
}

/// Where two segments cross inside both, not at an end of either: a crossing, which joins
/// nothing unless a junction marks it.
fn crossing(a: [Point; 2], b: [Point; 2]) -> Option<Point> {
    let [p, q] = a.map(|v| [v[0] as i128, v[1] as i128]);
    let [r, t] = b.map(|v| [v[0] as i128, v[1] as i128]);
    let (d1, d2) = ([q[0] - p[0], q[1] - p[1]], [t[0] - r[0], t[1] - r[1]]);
    let denominator = d1[0] * d2[1] - d1[1] * d2[0];
    if denominator == 0 {
        return None;
    }
    let (wx, wy) = (r[0] - p[0], r[1] - p[1]);
    let s_num = wx * d2[1] - wy * d2[0];
    let u_num = wx * d1[1] - wy * d1[0];
    let inside = |num: i128| {
        if denominator > 0 {
            0 < num && num < denominator
        } else {
            denominator < num && num < 0
        }
    };
    if !(inside(s_num) && inside(u_num)) {
        return None;
    }
    Some([
        (p[0] + d1[0] * s_num / denominator) as i64,
        (p[1] + d1[1] * s_num / denominator) as i64,
    ])
}

/// `Sheet elements`: what the root sheet draws, each kind apart. Wires and buses; junctions;
/// crossings, where two wires pass through each other with no junction and so join nothing;
/// labels by kind; pins marked intentionally open; and dangling terminals, which touch nothing.
pub(crate) fn elements_text(session: &Session) -> String {
    let read = (|| -> Result<String, String> {
        let (name, file) = root(session)?;
        let graph = file.graph()?;
        let (buses, wires): (Vec<_>, Vec<_>) = file.wires().iter().partition(|w| w.bus);
        let marked: BTreeSet<Point> = file.junctions().iter().map(|j| j.at).collect();
        let mut crossings = 0;
        for (i, a) in wires.iter().enumerate() {
            for b in &wires[i + 1..] {
                if crossing([a.a, a.b], [b.a, b.b]).is_some_and(|at| !marked.contains(&at)) {
                    crossings += 1;
                }
            }
        }
        let count = |kind: LabelKind| file.labels().iter().filter(|l| l.kind == kind).count();
        let list = |pins: &[PinId]| {
            let mut names: Vec<String> = pins.iter().map(|p| file.display(p)).collect();
            names.sort();
            if names.is_empty() { "none".to_owned() } else { names.join(", ") }
        };
        Ok(format!(
            "{name}: {} wire(s) · {} bus(es) · {} junction(s) · {crossings} crossing(s) with no \
             junction, joining nothing · labels: {} local, {} global, {} hierarchical · \
             intentionally open: {} · dangling: {}",
            wires.len(),
            buses.len(),
            file.junctions().len(),
            count(LabelKind::Local),
            count(LabelKind::Global),
            count(LabelKind::Hierarchical),
            list(&graph.open),
            list(&graph.dangling)
        ))
    })();
    read.unwrap_or_else(|why| format!("not read: {why}"))
}

/// `Sheet wire`: wire `number` of the root sheet — its two visible endpoints, whether it is a
/// bus, and its electrical net, as what removing it would split: the exact terminals on each side.
pub(crate) fn wire_text(session: &Session, number: &str) -> String {
    let read = (|| -> Result<String, String> {
        let (_, file) = root(session)?;
        let wire = wire_numbered(&file, number)?;
        let ends = format!(
            "({}, {}) → ({}, {}) mm",
            mm(wire.a[0]),
            mm(wire.a[1]),
            mm(wire.b[0]),
            mm(wire.b[1])
        );
        if wire.bus {
            return Ok(format!(
                "bus {} · {ends} · carries named members and joins no terminal by itself",
                number.trim()
            ));
        }
        let before = partition(&file)?;
        let mut without = file.clone();
        without.remove_wire(&wire.uuid)?;
        let after = partition(&without)?;
        let joined: Vec<&BTreeSet<PinId>> = before.difference(&after).collect();
        let split: Vec<String> = after
            .difference(&before)
            .map(|g| format!("{{{}}}", named(&file, g)))
            .collect();
        let net = match joined.as_slice() {
            [group] => {
                let pin = group.iter().next().expect("a group holds a terminal");
                let name = file
                    .graph()?
                    .name_of(pin)
                    .map_or_else(|| "an unnamed net".to_owned(), |n| format!("net {n}"));
                format!(
                    "on {name}: {} · removing it splits that net into {}",
                    named(&file, group),
                    split.join(" and ")
                )
            }
            [] => "removing it changes no net: another path joins the same terminals, or it \
                   touches none"
                .to_owned(),
            _ => format!("removing it changes {} nets", joined.len()),
        };
        Ok(format!("wire {} · {ends} · {net}", number.trim()))
    })();
    read.unwrap_or_else(|why| format!("not read: {why}"))
}

/// `Join preview`: the exact terminals `Connect` would put on one net, before anything is drawn.
pub(crate) fn join_text(session: &Session, from: &str, to: &str) -> String {
    let read = (|| -> Result<String, String> {
        let (_, file) = root(session)?;
        let (a, b) = (terminal_name(from)?, terminal_name(to)?);
        let mut joined = file.clone();
        joined.add_wire(
            file.terminal_at(a.0, a.1)?,
            file.terminal_at(b.0, b.1)?,
            "00000000-0000-4000-8000-000000000000",
        )?;
        let (before, after) = (partition(&file)?, partition(&joined)?);
        let merged: Vec<String> = before
            .difference(&after)
            .map(|g| format!("{{{}}}", named(&file, g)))
            .collect();
        Ok(match after.difference(&before).next() {
            None => format!("{} and {} are already one net", from.trim(), to.trim()),
            Some(one) => format!(
                "Connect joins {} into one net of {} terminal(s): {}",
                merged.join(" with "),
                one.len(),
                named(&file, one)
            ),
        })
    })();
    read.unwrap_or_else(|why| format!("not previewed: {why}"))
}

/// The edit that reroutes wire `number` through `via` (millimetres `x, y`): two wires from its
/// ends through that point. Refused unless every terminal keeps exactly the net it had, so a new
/// path never joins or splits anything on the way.
pub(crate) fn reroute(
    session: &Session,
    number: &str,
    via: &str,
    ids: &mut Identities,
) -> Result<(Edit, String), String> {
    let (name, file) = root(session)?;
    let wire = wire_numbered(&file, number)?;
    if wire.bus {
        return Err("a bus is not rerouted here".to_owned());
    }
    let (x, y) = via
        .split_once(',')
        .ok_or_else(|| format!("{via:?} is not a point: write it as x, y in mm"))?;
    let corner = [mm_to_nm(x.trim(), "Via X")?, mm_to_nm(y.trim(), "Via Y")?];
    if corner == wire.a || corner == wire.b {
        return Err("the via is an end of the wire; choose a point off it".to_owned());
    }
    let (first, second) = (ids.next(), ids.next());
    let mut moved = file.clone();
    moved.remove_wire(&wire.uuid)?;
    moved.add_wire(wire.a, corner, &first)?;
    moved.add_wire(corner, wire.b, &second)?;
    let (before, after) = (partition(&file)?, partition(&moved)?);
    if before != after {
        let changed: Vec<String> = before
            .symmetric_difference(&after)
            .map(|g| format!("{{{}}}", named(&file, g)))
            .collect();
        return Err(format!(
            "that path changes which terminals share a net ({}); choose another via",
            changed.join(", ")
        ));
    }
    let edit = |target, change| Edit::Sheet(kicad_edit::Edit { file: name.clone(), target, change });
    Ok((
        Edit::Batch(vec![
            edit(Target::Wire { uuid: wire.uuid.clone() }, Change::RemoveWire),
            edit(Target::Root, Change::AddWire { from: wire.a, to: corner, uuid: first }),
            edit(Target::Root, Change::AddWire { from: corner, to: wire.b, uuid: second }),
        ]),
        format!("Reroute wire {} through ({}, {}) mm", number.trim(), x.trim(), y.trim()),
    ))
}

/// The edit that wires terminal `from` to terminal `to` (`REF.PIN` each) on the root sheet: one
/// wire between their pin anchors. Refused when the sheet already joins them.
pub(crate) fn connect(
    session: &Session,
    from: &str,
    to: &str,
    ids: &mut Identities,
) -> Result<kicad_edit::Edit, String> {
    let (name, file) = root(session)?;
    let (a, b) = (terminal_name(from)?, terminal_name(to)?);
    if a == b {
        return Err(format!("{from} cannot be connected to itself"));
    }
    let sheet = circuit::sheet(session)?;
    let graph = sheet.graph();
    if let (Ok(x), Ok(y)) = (sheet.terminal(from.trim()), sheet.terminal(to.trim()))
        && let (Some(i), Some(j)) = (graph.group_of(x), graph.group_of(y))
        && i == j
    {
        return Err(format!("{from} and {to} are already one net on the sheet"));
    }
    Ok(kicad_edit::Edit {
        file: name,
        target: Target::Root,
        change: Change::AddWire {
            from: file.terminal_at(a.0, a.1)?,
            to: file.terminal_at(b.0, b.1)?,
            uuid: ids.next(),
        },
    })
}

/// The edit that names terminal `terminal`'s net `net`: a global label on its pin anchor.
pub(crate) fn label(
    session: &Session,
    terminal: &str,
    net: &str,
    ids: &mut Identities,
) -> Result<kicad_edit::Edit, String> {
    let (name, file) = root(session)?;
    let (reference, pin) = terminal_name(terminal)?;
    let net = net.trim();
    if net.is_empty() {
        return Err("type the net name the label gives".to_owned());
    }
    Ok(kicad_edit::Edit {
        file: name,
        target: Target::Root,
        change: Change::AddLabel {
            kind: LabelKind::Global,
            text: net.to_owned(),
            at: file.terminal_at(reference, pin)?,
            rotation_mdeg: 0,
            uuid: ids.next(),
        },
    })
}

/// The sheet terminal a selection names: a sheet pin, a port of an occurrence (`REF`, `PIN`), or
/// the contact a lead sits in.
pub(crate) fn terminal_of(session: &Session, object: &ObjectRef) -> Result<PinId, String> {
    let sheet = circuit::sheet(session)?;
    match &object.key {
        ObjectKey::SheetPin {
            sheet_path,
            symbol,
            pin,
        } => {
            let pin = PinId {
                path: sheet_path.clone(),
                symbol: symbol.clone(),
                number: pin.clone(),
            };
            sheet.placed_pin(&pin).cloned().ok_or_else(|| {
                format!("The selection no longer names pin {} of symbol {} on {}", pin.number, pin.symbol, pin.path)
            })
        }
        ObjectKey::Port { occurrence, port } => {
            let bindings = crate::driver::experiment::view::live::bindings_of(session)?;
            if let Some(b) = bindings.get(occurrence, port) {
                let pin = b.sheet_pin().ok_or_else(|| format!("{occurrence}.{port} has no sheet pin"))?;
                if let Some(label) = sheet.label(&pin)
                    && sheet.terminal(&label)? == &pin
                {
                    return Ok(pin);
                }
                return Err(format!("The sheet no longer holds the pin bound to {occurrence}.{port}"));
            }
            sheet.terminal(&format!("{occurrence}.{port}")).cloned()
        }
        ObjectKey::Contact { hole } => {
            let (_, contacts) = circuit::bench(session)?
                .ok_or("the project has no bench, so no lead sits in a contact")?;
            let row = contacts
                .rows()
                .iter()
                .find(|r| r.socket == *hole)
                .ok_or_else(|| format!("no lead sits in {hole}"))?;
            sheet.terminal(&format!("{}.{}", row.part, row.pin)).cloned()
        }
        _ => Err("the selection is not a terminal or a contact".to_owned()),
    }
}

/// The intended net and the actual strip of one terminal, each as a builder reads it.
pub(crate) fn reading(circuit: &Circuit, pin: &PinId) -> (String, String) {
    let graph = circuit.sheet.graph();
    let named = circuit
        .sheet
        .label(pin)
        .unwrap_or_else(|| "a sheet port".to_owned());
    let intended = match graph.group_of(pin) {
        Some(i) => {
            let name = graph
                .net_names
                .get(&i)
                .map(|n| n.iter().cloned().collect::<Vec<_>>().join(" = "))
                .unwrap_or_else(|| "unnamed".to_owned());
            format!("{named} · net {name}: {}", circuit.names(&graph.groups[i]).join(", "))
        }
        None if graph.open.contains(pin) => format!("{named} · deliberately unconnected"),
        None => format!("{named} · on no wire and no label"),
    };
    let actual = match &circuit.realized {
        None => format!("{named} · not compared: the project has no bench"),
        Some(realized) => match realized.groups.iter().find(|g| g.contains(pin)) {
            Some(strip) => format!("{named} · strip: {}", circuit.names(strip).join(", ")),
            None => format!("{named} · its lead sits in no contact"),
        },
    };
    (intended, actual)
}

/// What accepting the bench's proposed sheet writes, and what it leaves open (10, "Propose a
/// sheet from a partly wired board with one isolated pin").
pub(crate) struct Acceptance {
    /// Every wire the acceptance draws, as one batch: applied, and undone, as one edit.
    pub(crate) edit: Edit,
    /// How many wires the batch draws; none when the sheet already joins every group.
    pub(crate) wires: usize,
    /// The terminals the board leaves alone on a strip or seats in no hole, `REF.PIN`: shown,
    /// never wired and never marked unconnected, so they stay unresolved and the project stays
    /// savable.
    pub(crate) open: Vec<String>,
}

impl Acceptance {
    /// How a builder reads the proposal before accepting it.
    pub(crate) fn text(&self) -> String {
        let open = if self.open.is_empty() {
            "no terminal left open".to_owned()
        } else {
            format!("open connection, left unresolved: {}", self.open.join(", "))
        };
        if self.wires == 0 {
            format!("the sheet already joins every group the board joins · {open}")
        } else {
            format!(
                "{} wire(s) join the board's groups on the sheet · {open}",
                self.wires
            )
        }
    }
}

/// The first two terminals of different `parts` that one group of `sheet` joins: a connection
/// the sheet draws and the board does not make.
fn merged(sheet: &ProjectSheet, parts: &[BTreeSet<String>]) -> Option<(String, String)> {
    for group in sheet.intended() {
        let mut first: Option<(usize, String)> = None;
        for terminal in group.iter().filter_map(|pin| sheet.label(pin)) {
            let Some(index) = parts.iter().position(|p| p.contains(&terminal)) else {
                continue;
            };
            match &first {
                None => first = Some((index, terminal)),
                Some((at, seen)) if *at != index => return Some((seen.clone(), terminal)),
                Some(_) => {}
            }
        }
    }
    None
}

/// Accept the sheet the bench proposes: on the root sheet, wire every group of terminals the
/// board joins and the sheet does not join yet, and leave every isolated terminal open.
///
/// Read from the session alone: the board and the contact table through
/// [`propose_sheet`], the sheet through [`circuit::sheet`]. Only wires are added, one run per
/// group between pin anchors, so the builder's symbol layout and labels stay as they are. Every
/// part must already be on the sheet (Parts places a symbol with its leads, Place symbol draws
/// one): a part the sheet does not carry is refused by name, never placed from a guessed library
/// symbol. The wires are staged on a scratch copy and the sheet read back before anything is
/// answered: the acceptance is refused when the sheet would join what the board keeps apart, or
/// would leave apart what the board joins.
pub(crate) fn accept(session: &Session, ids: &mut Identities) -> Result<Acceptance, String> {
    let (layout, contacts) = circuit::bench(session)?
        .ok_or("the project has no bench yet, so there is no board to propose a sheet from")?;
    let proposal = propose_sheet(&layout, &contacts);
    if proposal.symbols.is_empty() {
        return Err(
            "no part is seated on the board yet, so there is no terminal group to propose"
                .to_owned(),
        );
    }
    let (name, file) = root(session)?;
    let missing: Vec<&str> = proposal
        .symbols
        .keys()
        .map(String::as_str)
        .filter(|part| !file.symbols().iter().any(|s| s.reference == *part))
        .collect();
    if !missing.is_empty() {
        return Err(format!(
            "{} {} on the board and not on {name}: seat a part through Parts, which places its \
             symbol with its leads, or draw it with Place symbol; no library symbol is guessed",
            missing.join(", "),
            if missing.len() == 1 { "is" } else { "are" }
        ));
    }
    // The board's partition: a lead seated in no hole is a group of its own.
    let mut parts = proposal.groups.clone();
    parts.extend(proposal.open.iter().map(|t| BTreeSet::from([t.clone()])));
    let mut open: Vec<String> = parts
        .iter()
        .filter(|p| p.len() == 1)
        .flatten()
        .cloned()
        .collect();
    open.sort();
    let sheet = circuit::sheet(session)?;
    if let Some((a, b)) = merged(&sheet, &parts) {
        return Err(format!(
            "{name} already joins {a} and {b}, which the board keeps apart; acceptance only adds \
             wires, so remove that connection or rewire the board first"
        ));
    }
    let graph = sheet.graph();
    let mut routes = lince_ecad::kicad::sheet::WireRoutes::new(&file)?;
    let mut edits = Vec::new();
    for group in &parts {
        // One run: each terminal the sheet does not already join to an earlier one is wired to
        // the last terminal drawn.
        let mut joined: BTreeSet<String> = BTreeSet::new();
        let mut previous: Option<lince_ecad::Point> = None;
        for terminal in group {
            let pin = sheet.terminal(terminal)?;
            let key = graph
                .group_of(pin)
                .map_or_else(|| terminal.clone(), |i| format!("sheet group {i}"));
            if !joined.insert(key) {
                continue;
            }
            let (reference, number) = terminal_name(terminal)?;
            let at = file.terminal_at(reference, number)?;
            if let Some(from) = previous {
                for (start, end) in routes.between(from, at)? {
                    edits.push(kicad_edit::Edit {
                        file: name.clone(),
                        target: Target::Root,
                        change: Change::AddWire {
                            from: start,
                            to: end,
                            uuid: ids.next(),
                        },
                    });
                }
            }
            previous = Some(at);
        }
    }
    // Stage on a scratch copy and read the sheet back.
    let mut files = circuit::kicad_files(session);
    let bytes = files
        .get(&name)
        .ok_or_else(|| format!("the root sheet {name} is not in the project"))?;
    let mut sources = BTreeMap::from([(name.clone(), Source::parse(&name, bytes)?)]);
    let staged = kicad_edit::apply(&mut sources, &edits)?;
    files.extend(staged.bytes);
    let after = ProjectSheet::read(&files)?;
    if let Some((a, b)) = merged(&after, &parts) {
        return Err(format!(
            "a proposed wire would join {a} and {b}, which the board keeps apart (it crosses \
             another pin); draw that net with Connect instead"
        ));
    }
    let drawn = after.graph();
    for group in parts.iter().filter(|p| p.len() > 1) {
        let mut held = group
            .iter()
            .map(|t| after.terminal(t).ok().and_then(|pin| drawn.group_of(pin)));
        let first = held.next().flatten();
        if first.is_none() || held.any(|g| g != first) {
            let each: Vec<&str> = group.iter().map(String::as_str).collect();
            return Err(format!(
                "the proposed wires do not join {} on {name}; nothing is accepted",
                each.join(", ")
            ));
        }
    }
    Ok(Acceptance {
        wires: edits.len(),
        edit: Edit::Batch(edits.into_iter().map(Edit::Sheet).collect()),
        open,
    })
}

/// The Sheet tools group.
pub(crate) fn controls(w: &mut World, body: NodeIdx, view: &Rc<Castle>) {
    let section = group(w, body, "Sheet tools");
    hierarchy::controls(w, section, view);
    let input = |w: &mut World, row: NodeIdx, name: &'static str, default: &str, width: f32| {
        caption(w, row, name);
        look::input(
            w,
            row,
            LayoutStyle::default().w(Sizing::Fixed(width)),
            name,
            default,
            64,
        )
    };

    // Place a symbol of the project's own library.
    let row = look::wrap_row(w, section);
    let symbol = input(w, row, "Library symbol", "", 160.);
    let designator = input(w, row, "Reference designator", "R1", 70.);
    let value = input(w, row, "Symbol value", "", 70.);
    let x = input(w, row, "Place X", "50.8", 60.);
    let y = input(w, row, "Place Y", "50.8", 60.);
    {
        let v = view.clone();
        look::button(w, row, "Place symbol", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let [lib_id, reference, value, x, y] =
                [symbol, designator, value, x, y].map(|f| look::field_text(w, f));
            let at = match (mm_to_nm(&x, "Place X"), mm_to_nm(&y, "Place Y")) {
                (Ok(x), Ok(y)) => [x, y],
                (Err(why), _) | (_, Err(why)) => return v.say(w, format!("Not placed: {why}")),
            };
            let mut ids = super::identities(&shared);
            let edit = place(&shared.session.borrow(), &lib_id, &reference, &value, at, &mut ids);
            match edit {
                Ok(edit) => super::apply_edit(
                    w,
                    &v,
                    &shared,
                    &format!("Place {lib_id} as {reference}"),
                    Edit::Sheet(edit),
                ),
                Err(why) => v.say(w, format!("Not placed: {why}")),
            }
        });
    }

    // Rename the selected symbol; its rows of the contact table follow in the same edit.
    let row = look::wrap_row(w, section);
    let renamed = input(w, row, "New reference", "", 70.);
    {
        let v = view.clone();
        look::button(w, row, "Rename reference", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let reference = look::field_text(w, renamed);
            let selected = shared.selected().map(|o| o.key);
            let edit = rename(&shared.session.borrow(), selected.as_ref(), &reference);
            match edit {
                Ok((edit, old)) => super::apply_edit(
                    w,
                    &v,
                    &shared,
                    &format!("Rename {old} to {}", reference.trim()),
                    Edit::Sheet(edit),
                ),
                Err(why) => v.say(w, format!("Not renamed: {why}")),
            }
        });
    }

    // Rotate, delete or copy the selected symbol: one guarded edit each, undone as one.
    let row = look::wrap_row(w, section);
    for action in ["Rotate symbol", "Delete symbol", "Copy symbol"] {
        let v = view.clone();
        look::button(w, row, action, move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let selected = shared.selected().map(|o| o.key);
            let mut ids = super::identities(&shared);
            let edit = {
                let session = shared.session.borrow();
                match action {
                    "Rotate symbol" => rotate(&session, selected.as_ref()),
                    "Delete symbol" => delete(&session, selected.as_ref()),
                    _ => copy(&session, selected.as_ref(), &mut ids),
                }
            };
            match edit {
                Ok((edit, said)) => super::apply_edit(w, &v, &shared, &said, Edit::Sheet(edit)),
                Err(why) => v.say(w, format!("{action} refused: {why}")),
            }
        });
    }

    // Wires (10, "Give a wire a visible endpoint and an electrical net"): what the sheet draws
    // by kind, one wire's ends and net, and a reroute that keeps every terminal's net.
    {
        let v = view.clone();
        super::value(w, section, "Sheet elements", move |w| {
            let Some(shared) = v.shared(w) else {
                return Arc::from("no project opened");
            };
            let _ = w.get(shared.turn);
            Arc::from(elements_text(&shared.session.borrow()))
        });
    }
    {
        // Rechecked on every change of the project, a substituted part's limits included.
        let v = view.clone();
        super::value(w, section, "Electrical rules", move |w| {
            let Some(shared) = v.shared(w) else {
                return Arc::from("no project opened");
            };
            let _ = w.get(shared.turn);
            let session = shared.session.borrow();
            Arc::from(match root(&session).and_then(|(_, file)| super::erc::nets_of(&file)) {
                Ok(nets) => super::erc::text(&super::erc::check(&nets)),
                Err(why) => format!("electrical rules not run: {why}"),
            })
        });
    }
    let row = look::wrap_row(w, section);
    let wire_number = input(w, row, "Wire number", "1", 50.);
    let via = input(w, row, "Via point", "", 90.);
    {
        let v = view.clone();
        super::value(w, section, "Sheet wire", move |w| {
            let Some(shared) = v.shared(w) else {
                return Arc::from("no project opened");
            };
            let _ = w.get(shared.turn);
            let number = w.field_value(wire_number).map(|(t, _)| t).unwrap_or_default();
            Arc::from(wire_text(&shared.session.borrow(), &number))
        });
    }
    {
        let v = view.clone();
        look::button(w, row, "Reroute wire", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let [number, via] = [wire_number, via].map(|f| look::field_text(w, f));
            let mut ids = super::identities(&shared);
            let edit = reroute(&shared.session.borrow(), &number, &via, &mut ids);
            match edit {
                Ok((edit, said)) => super::apply_edit(w, &v, &shared, &said, edit),
                Err(why) => v.say(w, format!("Not rerouted: {why}")),
            }
        });
    }

    // Connect two terminals, name a net, select a terminal.
    let row = look::wrap_row(w, section);
    let terminal = input(w, row, "Terminal", "R1.2", 70.);
    let other = input(w, row, "Other terminal", "R2.1", 70.);
    {
        let v = view.clone();
        super::value(w, section, "Join preview", move |w| {
            let Some(shared) = v.shared(w) else {
                return Arc::from("no project opened");
            };
            let _ = w.get(shared.turn);
            let [a, b] = [terminal, other].map(|f| w.field_value(f).map(|(t, _)| t).unwrap_or_default());
            Arc::from(join_text(&shared.session.borrow(), &a, &b))
        });
    }
    let net = input(w, row, "Net name", "SENSE", 90.);
    {
        let v = view.clone();
        look::button(w, row, "Connect", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let [from, to] = [terminal, other].map(|f| look::field_text(w, f));
            let mut ids = super::identities(&shared);
            let edit = connect(&shared.session.borrow(), &from, &to, &mut ids);
            match edit {
                Ok(edit) => super::apply_edit(
                    w,
                    &v,
                    &shared,
                    &format!("Connect {} to {}", from.trim(), to.trim()),
                    Edit::Sheet(edit),
                ),
                Err(why) => v.say(w, format!("Not connected: {why}")),
            }
        });
    }
    {
        let v = view.clone();
        look::button(w, row, "Label net", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let [at, name] = [terminal, net].map(|f| look::field_text(w, f));
            let mut ids = super::identities(&shared);
            let edit = label(&shared.session.borrow(), &at, &name, &mut ids);
            match edit {
                Ok(edit) => super::apply_edit(
                    w,
                    &v,
                    &shared,
                    &format!("Label {} as {}", at.trim(), name.trim()),
                    Edit::Sheet(edit),
                ),
                Err(why) => v.say(w, format!("Not labelled: {why}")),
            }
        });
    }
    {
        let v = view.clone();
        look::button(w, row, "Select sheet terminal", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let typed = look::field_text(w, terminal);
            let found = circuit::sheet(&shared.session.borrow())
                .and_then(|sheet| sheet.terminal(typed.trim()).cloned());
            let pin = match found {
                Ok(pin) => pin,
                Err(why) => return v.say(w, format!("Nothing selected: {why}")),
            };
            match ObjectRef::new(
                shared.project.clone(),
                Vec::new(),
                lince_ailuros_project::objects::Discipline::Electronics,
                ObjectKey::SheetPin {
                    sheet_path: pin.path,
                    symbol: pin.symbol,
                    pin: pin.number,
                },
            ) {
                Ok(object) => {
                    shared.select(w, Some(object));
                    v.say(w, format!("Selected {}.", typed.trim()));
                }
                Err(e) => v.say(w, format!("Nothing selected: {e}")),
            }
        });
    }

    // A jumper between the selected Contact and another hole.
    let row = look::wrap_row(w, section);
    let jumper_to = input(w, row, "Jumper to", "", 60.);
    {
        let v = view.clone();
        look::button(w, row, "Place jumper", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let contact = super::bench::contact(&shared);
            let other = look::field_text(w, jumper_to).trim().to_owned();
            if contact.is_empty() || other.is_empty() {
                return v.say(
                    w,
                    "A jumper needs both ends: select the Contact it starts at and type the hole \
                     in Jumper to.",
                );
            }
            if contact == other {
                return v.say(w, "A jumper needs two different holes.");
            }
            let id = jumper_id(&contact, &other);
            let part = format!("W{id:x}");
            // The jumper's identity, its appearance and both of its contact rows as ONE guarded
            // edit: a jumper with one end recorded and the other missing is never published.
            super::apply_edit(
                w,
                &v,
                &shared,
                &format!("Place jumper {part} from {contact} to {other}"),
                Edit::Batch(vec![
                    Edit::Bench(Command::DefineJumper {
                        id,
                        jumper: JumperDoc {
                            part: part.clone(),
                            bends: Vec::new(),
                            rgb: [200, 60, 60],
                        },
                    }),
                    Edit::Bench(Command::Occupy {
                        part: part.clone(),
                        pin: "1".to_owned(),
                        socket: contact.clone(),
                    }),
                    Edit::Bench(Command::Occupy {
                        part,
                        pin: "2".to_owned(),
                        socket: other,
                    }),
                ]),
            );
        });
    }
    {
        let v = view.clone();
        look::button(w, row, "Check continuity", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let turn = w.peek(shared.turn).unwrap_or_default();
            let observed = {
                let session = shared.session.borrow();
                match &*circuit::bound(&shared.project.0, turn, &session) {
                    Ok(circuit) => format!(
                        "{} · {} · observed only: nothing was written, the sheet and the bench \
                         are as they were wired",
                        circuit.comparison_text(),
                        circuit.projection_text()
                    ),
                    Err(why) => format!("not compared: {why}"),
                }
            };
            *shared.work.sheet.observed.borrow_mut() = Some(observed.clone());
            shared.changed(w);
            v.say(w, observed);
        });
    }

    // The sheet the bench proposes: previewed here as the session moves, written only by Accept
    // proposed sheet, as one edit that Undo takes back whole.
    let row = look::wrap_row(w, section);
    {
        let v = view.clone();
        look::button(w, row, "Accept proposed sheet", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let mut ids = super::identities(&shared);
            let accepted = accept(&shared.session.borrow(), &mut ids);
            match accepted {
                Ok(acceptance) if acceptance.wires == 0 => {
                    v.say(w, format!("Nothing to accept: {}.", acceptance.text()));
                }
                // The open connection is named in the edit's own summary, so it is shown whether
                // the session writes the wires or refuses them.
                Ok(acceptance) => {
                    let what = format!("Accept proposed sheet · {}", acceptance.text());
                    super::apply_edit(w, &v, &shared, &what, acceptance.edit);
                }
                Err(why) => v.say(w, format!("Nothing accepted: {why}")),
            }
        });
    }
    {
        let v = view.clone();
        look::status(w, row, "Proposed sheet", move |w| {
            let Some(shared) = v.shared(w) else {
                return Arc::from("no project opened");
            };
            let _ = w.get(shared.turn);
            // A preview mints nothing the project keeps: its identities are thrown away.
            let mut scratch = Identities::seeded("proposed sheet preview");
            Arc::from(match accept(&shared.session.borrow(), &mut scratch) {
                Ok(acceptance) => acceptance.text(),
                Err(why) => format!("no proposal: {why}"),
            })
        });
    }

    // The selected terminal's two answers, never merged.
    for (name, intended) in [("Intended net", true), ("Actual strip", false)] {
        let v = view.clone();
        look::status(w, section, name, move |w| {
            let Some(shared) = v.shared(w) else {
                return Arc::from("no project opened");
            };
            let turn = w.get(shared.turn);
            let Some(object) = shared.selected() else {
                return Arc::from("no terminal selected · press Select sheet terminal");
            };
            let session = shared.session.borrow();
            let pin = match terminal_of(&session, &object) {
                Ok(pin) => pin,
                Err(why) => return Arc::from(format!("no terminal: {why}")),
            };
            // The holes the Protoboard marks for each answer, when the project has a bench.
            let marked = circuit::highlight(&session, &pin).ok();
            Arc::from(match &*circuit::bound(&shared.project.0, turn, &session) {
                Ok(circuit) => {
                    let (net, strip) = reading(circuit, &pin);
                    match (intended, marked) {
                        (true, Some(h)) if !h.net.is_empty() => format!(
                            "{net} · leads in {}",
                            h.net
                                .iter()
                                .map(|(terminal, hole)| format!("{terminal} {hole}"))
                                .collect::<Vec<_>>()
                                .join(", ")
                        ),
                        (false, Some(h)) if !h.strip.is_empty() => {
                            format!("{strip} · holes {}", h.strip.join(", "))
                        }
                        (true, _) => net,
                        (false, _) => strip,
                    }
                }
                Err(why) => format!("unavailable: {why}"),
            })
        });
    }
    let v = view.clone();
    look::status(w, section, "Sheet observation", move |w| {
        let Some(shared) = v.shared(w) else {
            return Arc::from("no project opened");
        };
        let _ = w.get(shared.turn);
        match shared.work.sheet.observed.borrow().clone() {
            Some(text) => Arc::from(text),
            None => Arc::from(
                "nothing observed yet · press Check continuity to compare the intended nets with \
                 the actual strips",
            ),
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_ailuros_project::session::Seed;

    /// A two-pin symbol of the project's own library.
    const R: &str = r#"(symbol "R_Tool" (property "Reference" "R" (at 0 0 0)) (property "Value" "R" (at 0 0 0))
  (symbol "R_Tool_1_1"
    (pin passive line (at 0 3.81 270) (length 1.27) (name "~") (number "1"))
    (pin passive line (at 0 -3.81 90) (length 1.27) (name "~") (number "2"))))"#;

    fn run(session: &mut Session, edit: kicad_edit::Edit) {
        let preview = session.preview(&Edit::Sheet(edit)).unwrap();
        session.apply(preview).unwrap();
    }

    /// A three-pin header of the project's own library.
    const HEADER: &str = r#"(symbol "Conn_3" (property "Reference" "J" (at 0 0 0)) (property "Value" "Conn_3" (at 0 0 0))
  (symbol "Conn_3_1_1"
    (pin passive line (at -5.08 2.54 0) (length 2.54) (name "1") (number "1"))
    (pin passive line (at -5.08 0 0) (length 2.54) (name "2") (number "2"))
    (pin passive line (at -5.08 -2.54 0) (length 2.54) (name "3") (number "3"))))"#;

    /// Copy the header and the resistor into the project's library, then draw J1, R1 and R2 on
    /// the root sheet with Place symbol, unwired and unlabelled.
    fn draw_divider_parts(session: &mut Session, ids: &mut Identities) {
        let library = lince_ecad::kicad::component::LibraryFiles::resolve(
            session.bytes_of("electronics/sym-lib-table"),
            session.bytes_of("electronics/fp-lib-table"),
        )
        .unwrap();
        for (definition, name) in [(HEADER, "Conn_3"), (R, "R_Tool")] {
            run(
                session,
                kicad_edit::Edit {
                    file: library.symbols.clone(),
                    target: Target::Root,
                    change: Change::CopyLibrarySymbol {
                        definition: definition.to_owned(),
                        name: name.to_owned(),
                        footprint: format!("Ailuros:{name}"),
                    },
                },
            );
        }
        for (lib_id, reference, value, x) in [
            ("Ailuros:Conn_3", "J1", "Conn_3", 25_400_000),
            ("Ailuros:R_Tool", "R1", "10k", 50_800_000),
            ("Ailuros:R_Tool", "R2", "10k", 76_200_000),
        ] {
            let at = [x, 50_800_000];
            let edit = place(session, lib_id, reference, value, at, ids).unwrap();
            run(session, edit);
        }
    }

    /// One edit that lays a seven-row strip board (A through E of a row are one strip, rows are
    /// isolated), defines `jumpers` and seats every `(part, pin, hole)` of `table`.
    fn strip_board(jumpers: &[(u64, &str)], table: &[(&str, &str, &str)]) -> Edit {
        use lince_ailuros_project::bench::Surface;
        let mut board = Vec::new();
        for row in 1..=7_i64 {
            for (column, letter) in "ABCDE".chars().enumerate() {
                board.push(Edit::Bench(Command::DefineHole {
                    name: format!("{letter}{row}"),
                    group: format!("row{row}"),
                    at: [column as i64 * 2_540_000, (row - 1) * 2_540_000],
                    surface: Surface::Breadboard,
                }));
            }
        }
        for (id, part) in jumpers {
            board.push(Edit::Bench(Command::DefineJumper {
                id: *id,
                jumper: JumperDoc {
                    part: (*part).to_owned(),
                    bends: Vec::new(),
                    rgb: [200, 60, 60],
                },
            }));
        }
        for (part, pin, socket) in table {
            board.push(Edit::Bench(Command::Occupy {
                part: (*part).to_owned(),
                pin: (*pin).to_owned(),
                socket: (*socket).to_owned(),
            }));
        }
        Edit::Batch(board)
    }

    /// A blank project draws two resistors from its own library, wires R1.2 to R2.1, labels
    /// R1.1 VIN, and reads each terminal's intended net while no bench exists; every tool is one
    /// guarded edit, and Undo takes the last one back.
    #[test]
    fn the_tools_draw_a_divider_on_a_blank_sheet() {
        let (mut session, _) = Session::new_project("Tools", Seed::Sheet).unwrap();
        let mut ids = Identities::seeded("sheet-tools");
        let library = lince_ecad::kicad::component::LibraryFiles::resolve(
            session.bytes_of("electronics/sym-lib-table"),
            session.bytes_of("electronics/fp-lib-table"),
        )
        .unwrap();
        run(
            &mut session,
            kicad_edit::Edit {
                file: library.symbols.clone(),
                target: Target::Root,
                change: Change::CopyLibrarySymbol {
                    definition: R.to_owned(),
                    name: "R_Tool".to_owned(),
                    footprint: "Ailuros:R_Tool".to_owned(),
                },
            },
        );
        for (reference, x) in [("R1", 50_800_000), ("R2", 76_200_000)] {
            let at = [x, 50_800_000];
            let edit = place(&session, "Ailuros:R_Tool", reference, "10k", at, &mut ids).unwrap();
            run(&mut session, edit);
        }
        assert!(
            place(&session, "Ailuros:R_Tool", "R1", "1k", [0, 0], &mut ids)
                .unwrap_err()
                .contains("already places R1")
        );
        let wire = connect(&session, "R1.2", "R2.1", &mut ids).unwrap();
        run(&mut session, wire);
        assert!(
            connect(&session, "R2.1", "R1.2", &mut ids)
                .unwrap_err()
                .contains("already one net")
        );
        assert!(connect(&session, "R1.9", "R2.1", &mut ids).is_err());
        let vin = label(&session, "R1.1", "VIN", &mut ids).unwrap();
        run(&mut session, vin);

        let circuit = circuit::bind(&session).unwrap();
        let at = |name: &str| circuit.sheet.terminal(name).unwrap().clone();
        let (net, strip) = reading(&circuit, &at("R2.1"));
        assert_eq!(net, "R2.1 · net unnamed: R1.2, R2.1");
        assert_eq!(strip, "R2.1 · not compared: the project has no bench");
        assert_eq!(reading(&circuit, &at("R1.1")).0, "R1.1 · net VIN: R1.1");
        assert_eq!(reading(&circuit, &at("R2.2")).0, "R2.2 · on no wire and no label");

        session.undo().unwrap();
        let undone = circuit::bind(&session).unwrap();
        assert!(undone.sheet.net_names().is_empty(), "the label was the last edit");

        // 10 line 41: the wire's ends and net, a join previewed before it is drawn, a reroute
        // that keeps every net, one that would join a third terminal refused.
        let wire = wire_text(&session, "1");
        assert!(wire.starts_with("wire 1 · ("), "{wire}");
        assert!(wire.contains("on an unnamed net: R1.2, R2.1"), "{wire}");
        assert!(wire.contains("splits that net into {R1.2} and {R2.1}") || wire.contains("splits that net into {R2.1} and {R1.2}"), "{wire}");
        assert!(wire_text(&session, "2").contains("no wire 2"));
        let elements = elements_text(&session);
        assert!(elements.contains("1 wire(s)"), "{elements}");
        assert!(elements.ends_with("dangling: R1.1, R2.2"), "{elements}");
        let preview = join_text(&session, "R1.2", "R2.2");
        assert!(preview.contains("into one net of 3 terminal(s): R1.2, R2.1, R2.2"), "{preview}");
        assert!(join_text(&session, "R2.1", "R1.2").contains("already one net"));
        let (reroute_edit, said) = reroute(&session, "1", "63.5, 40.64", &mut ids).unwrap();
        assert_eq!(said, "Reroute wire 1 through (63.5, 40.64) mm");
        let preview = session.preview(&reroute_edit).unwrap();
        session.apply(preview).unwrap();
        assert!(elements_text(&session).contains("2 wire(s)"));
        let after = circuit::bind(&session).unwrap();
        let (x, y) = (after.sheet.terminal("R1.2").unwrap(), after.sheet.terminal("R2.1").unwrap());
        let graph = after.sheet.graph();
        assert_eq!(graph.group_of(x), graph.group_of(y), "the reroute kept the net");
        session.undo().unwrap();
        assert!(elements_text(&session).contains("1 wire(s)"), "undo takes the reroute back whole");
    }

    /// 10, `wire_from_blank`: in a blank project the sheet tools draw all seven terminals of the
    /// divider (J1, R1, R2) and name their three nets with global labels; the contact table is
    /// entered on a seven-row strip board with two jumpers. Moving W1 from C6 to E3, as one
    /// guarded edit, shorts SENSE to RET and leaves R1.2 alone on its strip, while the sheet keeps
    /// its three nets. Undo takes the move back; the project is saved and reopened, and both
    /// graphs are compared with the netlist written out here by hand.
    #[test]
    fn wire_from_blank() {
        use lince_ailuros_package::Limits;
        use lince_ailuros_package::read::Archive;
        use lince_ailuros_package::write::Expectation;
        use lince_ailuros_project::objects::Discipline;

        /// The independent netlist of 10's "The first three nets".
        const NETS: [(&str, &[&str]); 3] = [
            ("VIN", &["J1.1", "R1.1"]),
            ("SENSE", &["J1.2", "R1.2", "R2.1"]),
            ("RET", &["J1.3", "R2.2"]),
        ];
        /// 10's contact table: A through E of each row are one strip, rows are isolated.
        const TABLE: [(&str, &str, &str); 11] = [
            ("J1", "1", "A1"),
            ("J1", "2", "A2"),
            ("J1", "3", "A3"),
            ("R1", "1", "B1"),
            ("R1", "2", "B6"),
            ("R2", "1", "D2"),
            ("R2", "2", "D7"),
            ("W1", "1", "C2"),
            ("W1", "2", "C6"),
            ("W2", "1", "C3"),
            ("W2", "2", "C7"),
        ];

        let (mut session, _) = Session::new_project("Divider", Seed::Sheet).unwrap();
        session.install_writer(Discipline::Bench, super::super::bench::writer);
        let mut ids = Identities::seeded("wire_from_blank");
        draw_divider_parts(&mut session, &mut ids);

        // Name the three nets on the sheet.
        for (net, terminals) in NETS {
            for terminal in terminals {
                let edit = label(&session, terminal, net, &mut ids).unwrap();
                run(&mut session, edit);
            }
        }

        // Enter the board and the contact table.
        let apply = |session: &mut Session, edit: Edit| {
            let preview = session.preview(&edit).unwrap();
            session.apply(preview).unwrap();
        };
        apply(&mut session, strip_board(&[(1, "W1"), (2, "W2")], &TABLE));

        let netlist: Vec<BTreeSet<String>> = NETS
            .iter()
            .map(|(_, t)| t.iter().map(|s| (*s).to_owned()).collect())
            .collect();
        let read = |session: &Session| {
            let circuit = circuit::bind(session).unwrap();
            let named = |groups: &[BTreeSet<PinId>]| -> Vec<BTreeSet<String>> {
                let mut out: Vec<BTreeSet<String>> = groups
                    .iter()
                    .map(|g| circuit.names(g).into_iter().collect())
                    .collect();
                out.sort();
                out
            };
            let sheet = named(&circuit.sheet.intended());
            let bench = named(&circuit.realized.as_ref().unwrap().groups);
            let names = circuit.sheet.net_names();
            (sheet, bench, names, circuit.divergences.len())
        };
        let mut expected = netlist.clone();
        expected.sort();
        let (sheet, bench, names, differ) = read(&session);
        assert_eq!(sheet, expected, "the sheet draws the three nets");
        assert_eq!(bench, expected, "the bench joins the same three groups");
        assert_eq!(differ, 0);
        assert_eq!(names, BTreeSet::from(["RET", "SENSE", "VIN"].map(str::to_owned)));

        // Move W1 from C6 to E3, as one guarded edit of the contact table.
        apply(
            &mut session,
            Edit::Batch(vec![
                Edit::Bench(Command::Vacate {
                    part: "W1".to_owned(),
                    pin: "2".to_owned(),
                }),
                Edit::Bench(Command::Occupy {
                    part: "W1".to_owned(),
                    pin: "2".to_owned(),
                    socket: "E3".to_owned(),
                }),
            ]),
        );
        let (sheet, bench, _, differ) = read(&session);
        assert_eq!(sheet, expected, "the sheet is not edited by the bench");
        let set = |t: &[&str]| -> BTreeSet<String> { t.iter().map(|s| (*s).to_owned()).collect() };
        let mut moved = vec![
            set(&["J1.1", "R1.1"]),
            set(&["J1.2", "J1.3", "R2.1", "R2.2"]),
            set(&["R1.2"]),
        ];
        moved.sort();
        assert_eq!(bench, moved, "one short between SENSE and RET, and R1.2 isolated");
        assert!(differ > 0);
        let circuit = circuit::bind(&session).unwrap();
        let shorts = circuit
            .realized
            .as_ref()
            .unwrap()
            .groups
            .iter()
            .filter(|g| {
                let named: BTreeSet<String> = circuit.names(g).into_iter().collect();
                netlist.iter().filter(|net| !net.is_disjoint(&named)).count() > 1
            })
            .count();
        assert_eq!(shorts, 1, "exactly one short");

        // Undo, save, reopen, compare with the independent netlist.
        session.undo().unwrap();
        let (_, bench, _, differ) = read(&session);
        assert_eq!((bench, differ), (expected.clone(), 0), "undo restores the three groups");
        let dir = tempfile::tempdir().unwrap();
        let saved = dir.path().join("Divider.ailuros");
        let _ = session.save_revision(&saved, Expectation::absent()).unwrap();
        drop(session);
        let mut archive = Archive::open_path(&saved).unwrap();
        let (reopened, _) = Session::open(&mut archive, Limits::DEFAULT).unwrap();
        let (sheet, bench, names, differ) = read(&reopened);
        assert_eq!(sheet, expected, "the reopened sheet");
        assert_eq!(bench, expected, "the reopened bench");
        assert_eq!(differ, 0);
        assert_eq!(names, BTreeSet::from(["RET", "SENSE", "VIN"].map(str::to_owned)));
    }

    /// 10, "Propose a sheet from a partly wired board with one isolated pin": J1, R1 and R2 are
    /// drawn on a blank sheet with no wire, and the board is wired except W1, so R1.2 sits alone
    /// on row 6. The proposal shows R1.2 as the open connection and leaves it unresolved; the
    /// acceptance writes one wire per group as one edit, and the project saves with R1.2 still
    /// open. One Undo takes the whole acceptance back, and the placements, W2's two endpoints and
    /// the isolated R1.2 are all still there; the saved revision reopens as accepted.
    #[test]
    fn a_partly_wired_board_proposes_a_sheet_and_leaves_its_open_pin() {
        use lince_ailuros_package::Limits;
        use lince_ailuros_package::read::Archive;
        use lince_ailuros_package::write::Expectation;
        use lince_ailuros_project::bench::{Contacts, groups};
        use lince_ailuros_project::objects::Discipline;

        /// 10's contact table without W1: the board is wired but for one jumper.
        const PARTLY: [(&str, &str, &str); 9] = [
            ("J1", "1", "A1"),
            ("J1", "2", "A2"),
            ("J1", "3", "A3"),
            ("R1", "1", "B1"),
            ("R1", "2", "B6"),
            ("R2", "1", "D2"),
            ("R2", "2", "D7"),
            ("W2", "1", "C3"),
            ("W2", "2", "C7"),
        ];
        let set = |t: &[&str]| -> BTreeSet<String> { t.iter().map(|s| (*s).to_owned()).collect() };

        let (mut session, _) = Session::new_project("Partly", Seed::Sheet).unwrap();
        session.install_writer(Discipline::Bench, super::super::bench::writer);
        let mut ids = Identities::seeded("partly-wired");
        draw_divider_parts(&mut session, &mut ids);
        let edit = strip_board(&[(2, "W2")], &PARTLY);
        let preview = session.preview(&edit).unwrap();
        session.apply(preview).unwrap();

        let sheet = format!("{ELECTRONICS}{}", root(&session).unwrap().0);
        let sheet_before = session.bytes_of(&sheet).unwrap().to_vec();
        let layout_before = session.bytes_of("bench/layout.json").unwrap().to_vec();
        let contacts_before = session.bytes_of("bench/contacts.csv").unwrap().to_vec();
        let placements = |session: &Session| -> Vec<(String, [i64; 2])> {
            let (_, file) = root(session).unwrap();
            file.symbols()
                .iter()
                .map(|s| (s.reference.clone(), s.at))
                .collect()
        };
        let placed = placements(&session);
        assert_eq!(placed.len(), 3, "J1, R1 and R2 are drawn");

        let unwired = session.implementations().unwrap();
        assert_eq!(unwired.len(), 1);
        assert!(unwired[0].differences.iter().any(|d| d.contains("short: J1.1, R1.1")),
            "unconnected pins may not silently share a conductor: {unwired:?}");

        // The proposal: three groups to wire and R1.2 shown open.
        let acceptance = accept(&session, &mut ids).unwrap();
        assert_eq!(acceptance.wires, 3, "one wire for each group of two terminals");
        assert_eq!(acceptance.open, vec!["R1.2".to_owned()]);
        assert!(
            acceptance.text().contains("open connection, left unresolved: R1.2"),
            "{}",
            acceptance.text()
        );

        // Accepted as one edit: the sheet now draws the board's groups and leaves R1.2 alone.
        let preview = session.preview(&acceptance.edit).unwrap();
        session.apply(preview).unwrap();
        let read = |session: &Session| {
            let circuit = circuit::bind(session).unwrap();
            let mut drawn: Vec<BTreeSet<String>> = circuit
                .sheet
                .intended()
                .iter()
                .map(|g| circuit.names(g).into_iter().collect())
                .collect();
            drawn.sort();
            let r1_2 = circuit.sheet.terminal("R1.2").unwrap().clone();
            (drawn, circuit.sheet.graph().group_of(&r1_2).is_none())
        };
        let accepted = vec![
            set(&["J1.1", "R1.1"]),
            set(&["J1.2", "R2.1"]),
            set(&["J1.3", "R2.2"]),
        ];
        assert_eq!(read(&session), (accepted.clone(), true), "R1.2 is left open");
        assert!(session.implementations().unwrap()[0].passed());
        let again = accept(&session, &mut ids).unwrap();
        assert_eq!(again.wires, 0, "an accepted sheet has nothing left to propose");
        assert_eq!(again.open, vec!["R1.2".to_owned()], "and still shows R1.2 open");

        // Savable while R1.2 stays unresolved.
        let dir = tempfile::tempdir().unwrap();
        let saved = dir.path().join("Partly.ailuros");
        let _ = session
            .save_revision(&saved, Expectation::absent())
            .expect("a partly wired prototype saves");

        // One Undo takes the whole acceptance back, and nothing physical moves with it.
        session.undo().unwrap();
        assert_eq!(session.bytes_of(&sheet).unwrap(), sheet_before.as_slice());
        assert_eq!(read(&session), (Vec::new(), true), "no wire is left on the sheet");
        assert_eq!(placements(&session), placed, "every placement survives");
        assert_eq!(session.bytes_of("bench/layout.json").unwrap(), layout_before.as_slice());
        assert_eq!(
            session.bytes_of("bench/contacts.csv").unwrap(),
            contacts_before.as_slice()
        );
        let contacts = Contacts::read(&contacts_before).unwrap();
        assert_eq!(
            contacts.ends_of("W2").unwrap(),
            ["C3".to_owned(), "C7".to_owned()],
            "the jumper's endpoints survive"
        );
        let (layout, contacts) = circuit::bench(&session).unwrap().unwrap();
        assert!(
            groups(&layout, &contacts).contains(&set(&["R1.2"])),
            "the physical discrepancy survives: R1.2 is still alone on its strip"
        );
        let redo = accept(&session, &mut ids).unwrap();
        assert_eq!((redo.wires, redo.open), (3, vec!["R1.2".to_owned()]));

        // The saved revision reopens as accepted, R1.2 still open.
        drop(session);
        let mut archive = Archive::open_path(&saved).unwrap();
        let (reopened, _) = Session::open(&mut archive, Limits::DEFAULT).unwrap();
        assert_eq!(read(&reopened), (accepted, true));
    }

    /// `Rename reference` on the saved divider card, whose contact table seats J1.2 in A2 (02,
    /// "Rename J1, save and reopen. Resolve the same contact"). With J1.2 selected and the bench's
    /// writer installed as the Castle installs it, renaming to J5 is one edit that restages the
    /// sheet and `bench/contacts.csv` together: J5.2 sits in A2 and no row is left under J1.
    /// Without a selection, or to a blank name, nothing is renamed.
    #[test]
    fn a_rename_through_the_sheet_tools_renames_the_contact_rows_too() {
        use lince_ailuros_package::Limits;
        use lince_ailuros_package::read::Archive;
        use lince_ailuros_project::bench::{CONTACTS_PATH, Contacts};
        use lince_ailuros_project::objects::Discipline;

        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../institute/trails/ailuros/examples/Divider.ailuros"
        );
        let mut archive = Archive::open_path(std::path::Path::new(path)).unwrap();
        let (mut session, _) = Session::open(&mut archive, Limits::DEFAULT).unwrap();
        session.install_writer(Discipline::Bench, super::super::bench::writer);
        let contacts =
            |session: &Session| Contacts::read(session.bytes_of(CONTACTS_PATH).unwrap()).unwrap();
        assert_eq!(contacts(&session).socket_of("J1", "2"), Some("A2"));

        let pin = circuit::sheet(&session).unwrap().terminal("J1.2").unwrap().clone();
        let j1 = pin.symbol.clone();
        let selected = ObjectKey::SheetPin {
            sheet_path: pin.path,
            symbol: pin.symbol,
            pin: pin.number,
        };
        assert!(rename(&session, None, "J5").unwrap_err().starts_with("select the symbol first"));
        assert!(rename(&session, Some(&selected), " ").is_err());

        let (edit, old) = rename(&session, Some(&selected), "J5").unwrap();
        assert_eq!(old, "J1");
        let preview = session.preview(&Edit::Sheet(edit)).unwrap();
        let mut restaged = preview.sources.clone();
        restaged.sort();
        assert_eq!(
            restaged,
            vec![CONTACTS_PATH.to_owned(), "electronics/divider.kicad_sch".to_owned()]
        );
        session.apply(preview).unwrap();
        let table = contacts(&session);
        assert_eq!(table.socket_of("J5", "2"), Some("A2"));
        assert_eq!(table.socket_of("J1", "2"), None);
        let sheet = circuit::sheet(&session).unwrap();
        assert_eq!(sheet.terminal("J5.2").unwrap().symbol, j1, "the same symbol, renamed");
    }

    /// 10 line 40: the selected symbol is turned a quarter turn, copied with a fresh identity and
    /// the lowest free reference, and deleted, each one guarded edit that Undo takes back whole.
    #[test]
    fn a_symbol_is_rotated_copied_and_deleted_and_undo_restores_each() {
        use lince_ailuros_package::Limits;
        use lince_ailuros_package::read::Archive;

        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../institute/trails/ailuros/examples/Divider.ailuros"
        );
        let mut archive = Archive::open_path(std::path::Path::new(path)).unwrap();
        let (mut session, _) = Session::open(&mut archive, Limits::DEFAULT).unwrap();
        let pin = circuit::sheet(&session).unwrap().terminal("J1.2").unwrap().clone();
        let selected = ObjectKey::SheetPin {
            sheet_path: pin.path,
            symbol: pin.symbol.clone(),
            pin: pin.number,
        };
        let j1 = |session: &Session| selected_symbol(session, Some(&selected)).map(|(_, _, s)| s);
        assert!(rotate(&session, None).unwrap_err().starts_with("select the symbol first"));
        let before = j1(&session).unwrap();

        let (edit, said) = rotate(&session, Some(&selected)).unwrap();
        assert!(said.starts_with("Rotate J1 to "), "{said}");
        let preview = session.preview(&Edit::Sheet(edit)).unwrap();
        session.apply(preview).unwrap();
        let turned = j1(&session).unwrap();
        assert_eq!(turned.at, before.at, "turned about its anchor");
        assert_eq!(turned.rotation_mdeg, (before.rotation_mdeg + 90_000).rem_euclid(360_000));
        session.undo().unwrap();
        assert_eq!(j1(&session).unwrap().rotation_mdeg, before.rotation_mdeg);

        let mut ids = Identities::seeded("copy");
        let (edit, said) = copy(&session, Some(&selected), &mut ids).unwrap();
        let preview = session.preview(&Edit::Sheet(edit)).unwrap();
        session.apply(preview).unwrap();
        let copied = said.rsplit(' ').next().unwrap().to_owned();
        assert_ne!(copied, "J1");
        assert!(copied.starts_with('J'), "{said}");
        let (_, file, _) = selected_symbol(&session, Some(&selected)).unwrap();
        let copy = file.symbols().iter().find(|s| s.reference == copied).expect("the copy");
        assert_ne!(copy.uuid, before.uuid, "a fresh identity");
        assert_eq!((copy.lib_id.as_str(), copy.value.as_str()), (before.lib_id.as_str(), before.value.as_str()));
        session.undo().unwrap();

        let (edit, said) = delete(&session, Some(&selected)).unwrap();
        assert_eq!(said, "Delete J1");
        let preview = session.preview(&Edit::Sheet(edit)).unwrap();
        session.apply(preview).unwrap();
        assert!(j1(&session).is_err(), "J1 is gone");
        session.undo().unwrap();
        assert_eq!(j1(&session).unwrap().uuid, before.uuid, "Undo restores the same symbol");
    }
}
