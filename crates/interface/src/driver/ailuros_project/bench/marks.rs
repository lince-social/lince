//! The selected terminal's actual strip and intended net, drawn on the Protoboard view (routed from
//! Electronics, Ailuros 10 box 1).
//!
//! While a terminal is selected (a sheet pin, an occurrence port or a contact a lead is in), the
//! view draws two distinct marks from [`circuit::highlight`]:
//!
//! - **actual strip**: every hole electrically joined to the terminal's lead;
//! - **intended net**: the lead hole of every other terminal the sheet puts on its net.
//!
//! A lead hole in only one of the two sets is a **disagreement** and is drawn as one: a lead the
//! sheet joins that the board does not (on the intended net, off the strip), or a lead the board
//! joins that the sheet does not (on the strip, off the intended net). An empty hole of the strip
//! holds no lead, so it is strip only and nothing disagrees there. When the highlight cannot be
//! read, nothing is drawn and the reason is said.

use std::collections::{BTreeMap, BTreeSet};

use lince_ailuros_project::objects::ObjectKey;
use lince_ailuros_project::session::Session;
use lince_ecad::kicad::circuit::ProjectSheet;
use lince_ecad::kicad::sheet::PinId;

use super::parts::Mark;
use crate::driver::ailuros_project::circuit::{self, Highlight, kicad_files};

/// The marks of one selected terminal and the line that says them.
#[derive(Debug, PartialEq)]
pub(crate) struct Marked {
    pub(crate) line: String,
    pub(crate) marks: BTreeMap<String, Mark>,
}

/// The selected terminal's marks: `Ok(None)` when the selection names no terminal (nothing is
/// selected, it is not a terminal, or it is a contact no lead is in), `Err` with the reason when
/// the terminal's highlight cannot be read.
pub(crate) fn of(session: &Session, selected: &ObjectKey) -> Result<Option<Marked>, String> {
    let sheet = || ProjectSheet::read(&kicad_files(session));
    let pin = match selected {
        ObjectKey::SheetPin {
            sheet_path,
            symbol,
            pin,
        } => Some(sheet_pin(&sheet()?, sheet_path, symbol, pin)?),
        ObjectKey::Port { occurrence, port } => {
            let bound = crate::driver::experiment::view::live::bindings_of(session)?;
            let record = bound
                .get(occurrence, port)
                .ok_or_else(|| format!("occurrence {occurrence} has no port {port}"))?;
            let (Some(path), Some(symbol), Some(number)) = (
                record.sheet_path.as_ref(),
                record.symbol_uuid.as_ref(),
                record.pin.as_ref(),
            ) else {
                return Err(format!(
                    "port {port} of occurrence {occurrence} is bound to no sheet pin"
                ));
            };
            Some(sheet_pin(&sheet()?, path, symbol, number)?)
        }
        ObjectKey::Contact { hole } => {
            let Some((_, contacts)) = circuit::bench(session)? else {
                return Ok(None);
            };
            // A jumper end or an empty hole is no terminal of the sheet.
            match contacts.occupied().get(hole.as_str()) {
                Some(label) => sheet()?.terminal(label).ok().cloned(),
                None => None,
            }
        }
        _ => None,
    };
    let Some(pin) = pin else {
        return Ok(None);
    };
    let label = sheet()?
        .label(&pin)
        .ok_or("a sub-sheet port has no lead on the bench")?;
    let highlight = circuit::highlight(session, &pin)?;
    let (_, contacts) = circuit::bench(session)?.ok_or("the project has no bench to mark")?;
    let occupied: BTreeMap<String, String> = contacts
        .occupied()
        .into_iter()
        .map(|(hole, lead)| (hole.to_owned(), lead))
        .collect();
    Ok(Some(marks(&label, &highlight, &occupied)))
}

/// The placed pin a selection names: on its own sheet instance path, else on the one occurrence
/// of its symbol (a selection may carry the KiCad instance path the flattened sheet names `/`).
fn sheet_pin(
    sheet: &ProjectSheet,
    path: &str,
    symbol: &str,
    number: &str,
) -> Result<PinId, String> {
    let pins: Vec<PinId> = sheet
        .parts()?
        .into_iter()
        .flat_map(|part| part.pins.into_values())
        .filter(|id| id.symbol == symbol && id.number == number)
        .collect();
    if let Some(exact) = pins.iter().find(|id| id.path == path) {
        return Ok(exact.clone());
    }
    match pins.as_slice() {
        [one] => Ok(one.clone()),
        [] => Err(format!("the sheet has no pin {number} on symbol {symbol}")),
        _ => Err(format!(
            "symbol {symbol} is placed more than once and the selection's path {path} names \
             none of them"
        )),
    }
}

/// The marks of `label`'s highlight over the board's occupied holes (hole → lead label).
fn marks(label: &str, highlight: &Highlight, occupied: &BTreeMap<String, String>) -> Marked {
    let strip: BTreeSet<&str> = highlight.strip.iter().map(String::as_str).collect();
    let net: BTreeMap<&str, &str> = highlight
        .net
        .iter()
        .map(|(lead, hole)| (hole.as_str(), lead.as_str()))
        .collect();
    let mut out = BTreeMap::new();
    let mut disagree = Vec::new();
    for &hole in &strip {
        let mark = match (net.get(hole), occupied.get(hole)) {
            (Some(lead), _) => Mark::Net(format!(
                "intended net of {label} · {lead}'s lead, on its actual strip"
            )),
            (None, Some(lead)) if lead != label => {
                let why = format!(
                    "{lead} at {hole} is on {label}'s actual strip and not on its intended net"
                );
                disagree.push(why.clone());
                Mark::Disagrees(why)
            }
            (None, Some(_)) => Mark::Strip(format!("actual strip of {label} · its own lead")),
            (None, None) => Mark::Strip(format!("actual strip of {label}")),
        };
        out.insert(hole.to_owned(), mark);
    }
    for (&hole, &lead) in &net {
        if strip.contains(hole) {
            continue;
        }
        let why =
            format!("{lead} at {hole} is on {label}'s intended net and not on its actual strip");
        disagree.push(why.clone());
        out.insert(hole.to_owned(), Mark::Disagrees(why));
    }
    let list = |items: Vec<String>| {
        if items.is_empty() {
            "none".to_owned()
        } else {
            items.join(", ")
        }
    };
    let on_strip = list(strip.iter().map(|hole| (*hole).to_owned()).collect());
    let on_net = list(
        highlight
            .net
            .iter()
            .map(|(lead, hole)| format!("{lead} at {hole}"))
            .collect(),
    );
    let verdict = if disagree.is_empty() {
        "they agree".to_owned()
    } else {
        format!("disagreement: {}", disagree.join("; "))
    };
    let line = format!("{label} · actual strip {on_strip} · intended net {on_net} · {verdict}");
    Marked { line, marks: out }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_ailuros_project::bench::LayoutDoc;
    use lince_ailuros_project::session::{Edit, Seed};
    use lince_ecad::kicad::Identities;
    use lince_ecad::kicad::component::LibraryFiles;
    use lince_ecad::kicad::edit::{Change, Edit as Kicad, Target};

    const R: &str = r#"(symbol "R_Mark" (property "Reference" "R" (at 0 0 0)) (property "Value" "R" (at 0 0 0))
  (symbol "R_Mark_1_1"
    (pin passive line (at 0 3.81 270) (length 1.27) (name "~") (number "1"))
    (pin passive line (at 0 -3.81 90) (length 1.27) (name "~") (number "2"))))"#;

    fn run(session: &mut Session, edit: Edit) {
        let preview = session.preview(&edit).expect("it previews");
        session.apply(preview).expect("it applies");
    }

    /// Electronics' wrong-row setup (`circuit.rs`,
    /// `the_strip_and_the_net_differ_at_a_lead_on_the_wrong_row`): R1.2 wired to R2.1 on the
    /// sheet, R1.2's lead at A2, R2.1's lead at `r2_1`, on five-hole rows.
    fn marks_project(r2_1: &str) -> Session {
        let (mut session, _) = Session::new_project("Marks", Seed::Sheet).expect("a project");
        let library = LibraryFiles::resolve(
            session.bytes_of("electronics/sym-lib-table"),
            session.bytes_of("electronics/fp-lib-table"),
        )
        .expect("the tables resolve");
        run(
            &mut session,
            Edit::Sheet(Kicad {
                file: library.symbols.clone(),
                target: Target::Root,
                change: Change::CopyLibrarySymbol {
                    definition: R.to_owned(),
                    name: "R_Mark".to_owned(),
                    footprint: "Ailuros:R_Mark".to_owned(),
                },
            }),
        );
        let mut ids = Identities::seeded("marks");
        for (reference, x) in [("R1", 50_800_000), ("R2", 76_200_000)] {
            let edit = crate::driver::ailuros_project::sheet::place(
                &session,
                "Ailuros:R_Mark",
                reference,
                "10k",
                [x, 50_800_000],
                &mut ids,
            )
            .expect("it places");
            run(&mut session, Edit::Sheet(edit));
        }
        let wire =
            crate::driver::ailuros_project::sheet::connect(&session, "R1.2", "R2.1", &mut ids)
                .expect("it wires");
        run(&mut session, Edit::Sheet(wire));
        let layout = LayoutDoc::strips("marks", 5, "ABCDE", 2_540_000).expect("a board");
        run(
            &mut session,
            Edit::Batch(vec![
                Edit::Source {
                    path: "bench/layout.json".to_owned(),
                    bytes: layout.write().expect("it writes"),
                },
                Edit::Source {
                    path: "bench/contacts.csv".to_owned(),
                    bytes: format!("part,pin,socket\nR1,1,A1\nR1,2,A2\nR2,1,{r2_1}\nR2,2,C3\n")
                        .into_bytes(),
                },
            ]),
        );
        session
    }

    fn r1_2(session: &Session) -> ObjectKey {
        let sheet = ProjectSheet::read(&kicad_files(session)).expect("it reads");
        let pin = sheet.terminal("R1.2").expect("R1.2").clone();
        ObjectKey::SheetPin {
            sheet_path: pin.path,
            symbol: pin.symbol,
            pin: pin.number,
        }
    }

    fn kinds(marked: &Marked) -> BTreeMap<&str, &'static str> {
        marked
            .marks
            .iter()
            .map(|(hole, mark)| {
                let kind = match mark {
                    Mark::Strip(_) => "strip",
                    Mark::Net(_) => "net",
                    Mark::Disagrees(_) => "disagrees",
                    _ => "other",
                };
                (hole.as_str(), kind)
            })
            .collect()
    }

    #[test]
    fn the_strip_and_the_net_are_two_marks_and_a_wrong_row_disagrees() {
        // Right row: R2.1 at B2 is on R1.2's strip and its net; nothing disagrees.
        let right = marks_project("B2");
        let marked = of(&right, &r1_2(&right))
            .expect("it reads")
            .expect("a terminal");
        assert_eq!(
            kinds(&marked),
            BTreeMap::from([
                ("A2", "strip"),
                ("B2", "net"),
                ("C2", "strip"),
                ("D2", "strip"),
                ("E2", "strip"),
            ])
        );
        assert!(marked.line.ends_with("they agree"), "{}", marked.line);

        // Wrong row: R2.1 at B4. The strip stays row 2, B2 is an empty strip hole, and B4 is on
        // the intended net only: a disagreement, named in the line.
        let wrong = marks_project("B4");
        let marked = of(&wrong, &r1_2(&wrong))
            .expect("it reads")
            .expect("a terminal");
        assert_eq!(
            kinds(&marked),
            BTreeMap::from([
                ("A2", "strip"),
                ("B2", "strip"),
                ("B4", "disagrees"),
                ("C2", "strip"),
                ("D2", "strip"),
                ("E2", "strip"),
            ])
        );
        assert!(
            marked.line.contains(
                "disagreement: R2.1 at B4 is on R1.2's intended net and not on its actual strip"
            ),
            "{}",
            marked.line
        );

        // The contact R1.2's lead is in selects the same terminal; an empty hole selects none.
        let by_contact = of(
            &wrong,
            &ObjectKey::Contact {
                hole: "A2".to_owned(),
            },
        )
        .expect("it reads")
        .expect("a terminal");
        assert_eq!(by_contact, marked);
        let empty = of(
            &wrong,
            &ObjectKey::Contact {
                hole: "E5".to_owned(),
            },
        )
        .expect("it reads");
        assert!(empty.is_none());
    }

    #[test]
    fn a_lead_the_board_joins_and_the_sheet_does_not_disagrees() {
        // R2.2 is not on R1.2's net; its lead at C2 shares R1.2's strip.
        let mut session = marks_project("B2");
        run(
            &mut session,
            Edit::Source {
                path: "bench/contacts.csv".to_owned(),
                bytes: b"part,pin,socket\nR1,1,A1\nR1,2,A2\nR2,1,B2\nR2,2,C2\n".to_vec(),
            },
        );
        let marked = of(&session, &r1_2(&session))
            .expect("it reads")
            .expect("a terminal");
        assert_eq!(kinds(&marked)["C2"], "disagrees");
        assert_eq!(kinds(&marked)["B2"], "net");
        assert!(
            marked
                .line
                .contains("R2.2 at C2 is on R1.2's actual strip and not on its intended net"),
            "{}",
            marked.line
        );
    }
}
