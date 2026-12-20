//! A board's copper as selectable path calculations (Ailuros 12, **Turn the estimates in
//! `ecad::routing::inspect` into selectable path calculations**).
//!
//! - `Set … board copper` states the board's foil and via plating thickness and its material:
//!   resistivity at a reference temperature and its temperature coefficient. Until it is stated
//!   the board file's stackup is read and the rest is named as assumed in `Unknown`.
//! - `State estimated path` states a lumped resistance between two pads of one net. While one
//!   stands, the account and the trace take the net as its estimated paths alone.
//! - `Replace estimated path with extracted elements` removes every estimated path of the pad's
//!   net: their resistance leaves the voltage drop and the heat, and the net's extracted copper
//!   carries it from then.
//! - `Set … pad contact` states the contact where a lead or cable meets a board pad.
//! - `Calculate path` solves the copper between two pads at a current and temperature: the
//!   resistance, the drop, the loss, and each element with its share, place and revision.

use std::rc::Rc;
use std::sync::Arc;

use lince_ailuros_project::RevisionId;
use lince_ailuros_project::power::board::{self, BoardInput};
use lince_ailuros_project::power::copper::{self, Calculated};
use lince_ailuros_project::power::record::{self, BoardCopper, Pin, PowerRecord, Stated};
use lince_ailuros_project::session::Session;
use lince_content::reactive::RtExt;
use lince_content::rows::NodeIdx;
use lince_content::world::World;
use lince_controls::look;
use lince_ecad::kicad::board::BoardFile;

use super::{Castle, account_in, ambient_of, done, field, number, power_of, stage};

/// A board the project holds: its member path, parsed file and revision.
pub(super) type Board = (String, BoardFile, RevisionId);

/// Every board `session` holds.
pub(super) fn boards_of(session: &Session) -> Result<Vec<Board>, String> {
    session
        .sources()
        .iter()
        .filter(|(path, _)| path.starts_with("electronics/") && path.ends_with(".kicad_pcb"))
        .map(|(path, staged)| {
            let file = BoardFile::parse(&path["electronics/".len()..], &staged.bytes)?;
            let revision = RevisionId(format!("{path} sha256 {}", staged.digest));
            Ok((path.clone(), file, revision))
        })
        .collect()
}

/// `boards` as the account takes them.
pub(super) fn inputs(boards: &[Board]) -> Vec<BoardInput<'_>> {
    boards.iter().map(input).collect()
}

fn input(board: &Board) -> BoardInput<'_> {
    BoardInput {
        path: &board.0,
        file: &board.1,
        revision: board.2.clone(),
    }
}

/// The one board that places `pin`'s part.
fn board_of<'a>(boards: &'a [Board], pin: &Pin) -> Result<&'a Board, String> {
    let placing: Vec<&Board> = boards
        .iter()
        .filter(|(_, file, _)| board::places(file, &pin.part))
        .collect();
    match placing.as_slice() {
        [one] => Ok(*one),
        [] => Err(format!("no board of the project places {}", pin.part)),
        _ => Err(format!("{} is placed on more than one board", pin.part)),
    }
}

/// The board called `typed`: its member path or file name, or the only board when left empty.
fn board_called<'a>(boards: &'a [Board], typed: &str) -> Result<&'a Board, String> {
    let typed = typed.trim();
    let found: Vec<&Board> = boards
        .iter()
        .filter(|(path, _, _)| {
            typed.is_empty() || path.as_str() == typed || path.ends_with(&format!("/{typed}"))
        })
        .collect();
    match found.as_slice() {
        [one] => Ok(*one),
        [] if boards.is_empty() => Err("the project has no board".to_owned()),
        [] => Err(format!("the project has no board called {typed}")),
        _ => Err("the project has more than one board: name the board".to_owned()),
    }
}

/// Two pads of one board, `from` and `to`, typed as `J1.1`.
fn pads<'a>(boards: &'a [Board], from: &str, to: &str) -> Result<(&'a Board, Pin, Pin), String> {
    let from = Pin::parse(from).map_err(|e| e.to_string())?;
    let to = Pin::parse(to).map_err(|e| e.to_string())?;
    let board = board_of(boards, &from)?;
    if !board::places(&board.1, &to.part) {
        return Err(format!(
            "{} places {} but not {}: a path runs within one board",
            board.0, from.part, to.part
        ));
    }
    Ok((board, from, to))
}

fn save(session: &mut Session, power: &PowerRecord, what: &str) -> Result<(), String> {
    stage(
        session,
        record::PATH,
        power.bytes().map_err(|e| e.to_string())?,
        what,
    )
}

fn basis_word(basis: Stated) -> &'static str {
    match basis {
        Stated::Measured => "measured",
        Stated::Estimated => "estimated",
    }
}

/// The copper of board `typed` as the builder states it: foil and plating thickness (µm),
/// material, resistivity (Ω·m) at a reference temperature (°C) and its coefficient (/K).
pub(crate) fn set_board_copper_in(
    session: &mut Session,
    typed: &str,
    [copper_um, plating_um, material, rho, reference, alpha]: &[String; 6],
    (basis, source): (Stated, &str),
) -> Result<String, String> {
    let boards = boards_of(session)?;
    let (path, _, _) = board_called(&boards, typed)?;
    let stated = BoardCopper {
        board: path.clone(),
        copper_um: number(copper_um, "Copper (µm)")?,
        plating_um: number(plating_um, "Via plating (µm)")?,
        material: material.clone(),
        resistivity_ohm_m: number(rho, "Resistivity (Ω·m)")?,
        reference_c: number(reference, "Reference (°C)")?,
        alpha_per_k: number(alpha, "Coefficient (/K)")?,
        basis,
        source: source.to_owned(),
        revision: 0,
    };
    let mut power = power_of(session)?;
    let before = power
        .set_board_copper(stated.clone())
        .map_err(|e| e.to_string())?;
    save(session, &power, "Set board copper")?;
    Ok(format!(
        "Copper of {path} ({}): {} → {} µm foil, {} µm via plating, {} {} Ω·m at {} °C, α {}/K. \
         Every extracted element of the board follows it.",
        basis_word(basis),
        before.map_or_else(
            || "read from the board file, the rest assumed".to_owned(),
            |b| format!("{} µm foil, {} µm plating", b.copper_um, b.plating_um)
        ),
        stated.copper_um,
        stated.plating_um,
        stated.material,
        stated.resistivity_ohm_m,
        stated.reference_c,
        stated.alpha_per_k
    ))
}

/// States an estimated path of `ohms` between pads `from` and `to`: it stands for their net in
/// the account and the trace until it is replaced with the extracted elements.
pub(crate) fn state_path_in(
    session: &mut Session,
    (from, to): (&str, &str),
    ohms: f64,
    source: &str,
) -> Result<String, String> {
    let boards = boards_of(session)?;
    let (board, from, to) = pads(&boards, from, to)?;
    let at = input(board);
    let net = copper::pad_net(&at, &from).map_err(|e| e.to_string())?;
    let other = copper::pad_net(&at, &to).map_err(|e| e.to_string())?;
    if net != other {
        return Err(format!(
            "{} is on net {net} and {} on net {other}: a path runs within one net",
            from.label(),
            to.label()
        ));
    }
    let mut power = power_of(session)?;
    let what = format!("{} → {} (net {net})", from.label(), to.label());
    let before = power
        .set_path((board.0.as_str(), net.as_str()), from, to, ohms, (Stated::Estimated, source))
        .map_err(|e| e.to_string())?;
    save(session, &power, "State estimated path")?;
    Ok(format!(
        "Estimated path {what} of {}: {} → {ohms} Ω. It stands for net {net} until it is \
         replaced with the extracted elements.",
        board.0,
        before.map_or_else(|| "none stated".to_owned(), |b| format!("{b} Ω"))
    ))
}

/// Replaces every estimated path of the net pad `pad` is on with the net's extracted elements:
/// the estimates are removed from the record, and the account at `ambient_c` before and after
/// says what left the conduction loss.
pub(crate) fn replace_path_in(
    session: &mut Session,
    pad: &str,
    ambient_c: Option<f64>,
) -> Result<String, String> {
    let pad = Pin::parse(pad).map_err(|e| e.to_string())?;
    let boards = boards_of(session)?;
    let board = board_of(&boards, &pad)?;
    let net = copper::pad_net(&input(board), &pad).map_err(|e| e.to_string())?;
    let before = account_in(session, ambient_c);
    let mut power = power_of(session)?;
    let removed = power
        .replace_paths(&board.0, &net)
        .map_err(|e| e.to_string())?;
    save(session, &power, "Replace estimated path with extracted elements")?;
    let after = account_in(session, ambient_c);
    let gone: Vec<String> = removed
        .iter()
        .map(|p| format!("{} {} Ω", p.what(), p.ohms))
        .collect();
    let mut said = format!(
        "Removed from {}: {}. Net {net} is its extracted copper from now on.",
        board.0,
        gone.join("; ")
    );
    match (before, after) {
        (Ok(b), Ok(a)) => said.push_str(&format!(
            " Conduction loss {:.6} W → {:.6} W.",
            b.conduction_w, a.conduction_w
        )),
        (Err(_), Ok(a)) => {
            said.push_str(&format!(" Conduction loss now {:.6} W.", a.conduction_w));
        }
        (_, Err(why)) => said.push_str(&format!(" The account does not follow yet: {why}")),
    }
    Ok(said)
}

/// States the contact where a lead or cable meets pad `pad` of the board placing it.
pub(crate) fn set_pad_contact_in(
    session: &mut Session,
    pad: &str,
    ohms: f64,
    (basis, source): (Stated, &str),
) -> Result<String, String> {
    let pad = Pin::parse(pad).map_err(|e| e.to_string())?;
    let boards = boards_of(session)?;
    let (path, _, _) = board_of(&boards, &pad)?;
    let mut power = power_of(session)?;
    let before = power
        .set_pad_contact(path, pad.clone(), ohms, (basis, source))
        .map_err(|e| e.to_string())?;
    save(session, &power, "Set pad contact")?;
    Ok(format!(
        "Contact on pad {} of {path}: {} → {ohms} Ω ({}).",
        pad.label(),
        before.map_or_else(|| "none stated".to_owned(), |b| format!("{b} Ω")),
        basis_word(basis)
    ))
}

/// The copper path between pads `from` and `to` at `amps`, with the copper at `celsius` (its
/// material's reference when `None`).
pub(crate) fn calculate_in(
    session: &Session,
    (from, to): (&str, &str),
    amps: f64,
    celsius: Option<f64>,
) -> Result<Calculated, String> {
    let boards = boards_of(session)?;
    let (board, from, to) = pads(&boards, from, to)?;
    let power = power_of(session)?;
    copper::calculate(
        session.project(),
        &input(board),
        &power,
        (&from, &to),
        amps,
        celsius,
    )
    .map_err(|e| e.to_string())
}

/// The board copper controls, mounted under the account: `ambient` is the account's typed
/// ambient.
pub(super) fn controls(w: &mut World, section: NodeIdx, view: &Rc<Castle>, ambient: NodeIdx) {
    // The board's copper.
    let row = look::wrap_row(w, section);
    let board_name = field(w, row, "Board (empty: the only one)", "", 140.);
    let copper_fields = [
        ("Copper (µm)", "35", 50.),
        ("Via plating (µm)", "25", 50.),
        ("Material", "annealed copper", 120.),
        ("Resistivity (Ω·m)", "1.724e-8", 80.),
        ("Reference (°C)", "20", 50.),
        ("Coefficient (/K)", "0.00393", 70.),
    ];
    let copper_typed = copper_fields.map(|(name, initial, width)| field(w, row, name, initial, width));
    let copper_source = field(w, row, "Copper source", "", 160.);
    for (label, basis) in [
        ("Set measured board copper", Stated::Measured),
        ("Set estimated board copper", Stated::Estimated),
    ] {
        let v = view.clone();
        look::button(w, row, label, move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let typed = copper_typed.map(|f| look::field_text(w, f));
            let said = set_board_copper_in(
                &mut shared.session.borrow_mut(),
                &look::field_text(w, board_name),
                &typed,
                (basis, &look::field_text(w, copper_source)),
            );
            done(w, &v, &shared, said);
        });
    }

    // A path between two pads: estimated, replaced, calculated.
    let row = look::wrap_row(w, section);
    let from = field(w, row, "Power path from pad", "J1.1", 60.);
    let to = field(w, row, "Power path to pad", "U1.1", 60.);
    let path_ohms = field(w, row, "Estimated path (Ω)", "", 60.);
    let path_source = field(w, row, "Path source", "", 160.);
    {
        let v = view.clone();
        look::button(w, row, "State estimated path", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let (a, b) = (look::field_text(w, from), look::field_text(w, to));
            let said = number(&look::field_text(w, path_ohms), "Estimated path (Ω)").and_then(
                |ohms| {
                    state_path_in(
                        &mut shared.session.borrow_mut(),
                        (&a, &b),
                        ohms,
                        &look::field_text(w, path_source),
                    )
                },
            );
            done(w, &v, &shared, said);
        });
    }
    {
        let v = view.clone();
        look::button(w, row, "Replace estimated path with extracted elements", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let pad = look::field_text(w, from);
            let said = ambient_of(&look::field_text(w, ambient))
                .and_then(|t| replace_path_in(&mut shared.session.borrow_mut(), &pad, t));
            done(w, &v, &shared, said);
        });
    }
    let row = look::wrap_row(w, section);
    let amps = field(w, row, "Path current (A)", "1", 50.);
    let celsius = field(w, row, "Copper at (°C) (empty: reference)", "", 60.);
    let typed = move |w: &mut World| -> Result<(String, String, f64, Option<f64>), String> {
        let current = number(&look::field_text(w, amps), "Path current (A)")?;
        let at = look::field_text(w, celsius);
        let at = if at.trim().is_empty() {
            None
        } else {
            Some(number(&at, "Copper at (°C)")?)
        };
        Ok((look::field_text(w, from), look::field_text(w, to), current, at))
    };
    {
        let v = view.clone();
        look::button(w, row, "Calculate path", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let said = typed(w).and_then(|(a, b, current, at)| {
                calculate_in(&shared.session.borrow(), (&a, &b), current, at)
                    .map(|c| format!("Path {}", c.text()))
            });
            match said {
                Ok(said) => v.say(w, said),
                Err(why) => v.say(w, why),
            }
        });
    }
    {
        let v = view.clone();
        look::status(w, section, "Path calculation", move |w| {
            let Some(shared) = v.shared(w) else {
                return Arc::from("no project opened");
            };
            let _ = w.get(shared.turn);
            let said = typed(w).and_then(|(a, b, current, at)| {
                calculate_in(&shared.session.borrow(), (&a, &b), current, at)
            });
            match said {
                Ok(c) => Arc::from(c.text()),
                Err(why) => Arc::from(format!("not calculated: {why}")),
            }
        });
    }

    // The contact where a lead or cable meets a pad.
    let row = look::wrap_row(w, section);
    let pad = field(w, row, "Pad", "J1.1", 60.);
    let pad_ohms = field(w, row, "Pad contact (Ω)", "", 60.);
    let pad_source = field(w, row, "Pad contact source", "", 160.);
    for (label, basis) in [
        ("Set measured pad contact", Stated::Measured),
        ("Set estimated pad contact", Stated::Estimated),
    ] {
        let v = view.clone();
        look::button(w, row, label, move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let typed_pad = look::field_text(w, pad);
            let said = number(&look::field_text(w, pad_ohms), "Pad contact (Ω)").and_then(|ohms| {
                set_pad_contact_in(
                    &mut shared.session.borrow_mut(),
                    &typed_pad,
                    ohms,
                    (basis, &look::field_text(w, pad_source)),
                )
            });
            done(w, &v, &shared, said);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::super::{account_kept_in, selected_pin, state_load, state_supply};
    use super::*;
    use lince_ailuros_project::objects::ObjectKey;
    use lince_ailuros_project::power::network;
    use lince_ailuros_project::session::Seed;

    /// J1 feeds U1 and U2. VIN is a 0.5 mm F.Cu track from J1.1 (5, 5) to U2.1 (45, 5) with a
    /// 0.3 mm branch from its middle down to U1.1 (25, 15). GND returns U2 through a 0.5 mm F.Cu
    /// track, a via and the 0.5 mm B.Cu track to J1.2 (5, 25), and U1 through 4 mm and 2 mm
    /// 0.25 mm tracks and a via onto the middle of that B.Cu track. The file states 70 µm foil
    /// and a 1.6 mm board; vias are 0.4 mm drills.
    const TEE: &[u8] = include_bytes!("../../../../../ecad/tests/fixtures/power-tee.kicad_pcb");
    const BOARD: &str = "electronics/tee.kicad_pcb";

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() <= 1e-9 * (1.0 + b.abs())
    }

    /// `ρ L / (w t)` of a track, at 20 °C on foil `um` thick.
    fn track(length_mm: f64, width_mm: f64, um: f64) -> f64 {
        1.724e-8 * length_mm * 1e-3 / (width_mm * 1e-3 * um * 1e-6)
    }

    /// A via barrel: `ρ · 1.6 mm / (π · 25 µm · (0.4 mm − 25 µm))`.
    fn via() -> f64 {
        1.724e-8 * 1.6e-3 / (std::f64::consts::PI * 25e-6 * (0.4e-3 - 25e-6))
    }

    /// U1's and U2's rail voltages from 5 V by Kirchhoff, U1 drawing 0.5 A and U2 1.0 A, with
    /// foil `um` thick, the drops `(to U1, to U2)` across an estimated VIN in place of its
    /// copper's when given, and a contact of `pad` Ω on J1.1.
    fn rails(um: f64, estimated: Option<(f64, f64)>, pad: f64) -> (f64, f64) {
        let t = |l: f64, w: f64| track(l, w, um);
        let (u1_in, u2_in) = estimated.unwrap_or((
            1.5 * t(20.0, 0.5) + 0.5 * t(10.0, 0.3),
            1.5 * t(20.0, 0.5) + t(20.0, 0.5),
        ));
        let shared = 1.5 * t(20.0, 0.5) + 1.5 * pad;
        let u1 = 5.0 - u1_in - 0.5 * (t(4.0, 0.25) + via() + t(2.0, 0.25)) - shared;
        let u2 = 5.0 - u2_in - (t(10.0, 0.5) + via() + t(10.0, 0.5)) - shared;
        (u1, u2)
    }

    fn rail(session: &Session, part: &str) -> f64 {
        let a = account_in(session, Some(20.0)).unwrap();
        a.loads.iter().find(|l| l.part == part).unwrap().volts
    }

    /// 12, "Turn the estimates in `ecad::routing::inspect` into selectable path calculations.
    /// Include cable and contact resistance, vias, copper thickness, material and temperature.
    /// Identify the route, return and revision each estimate covers. Split branches into separate
    /// elements before solving. Deliver losses by location to 07 and the matching elements to 13.
    /// Replacing an estimated path with extracted elements must remove its old resistance." And
    /// 12, "Follow power … through converters, connectors, conductors and return paths to each
    /// load", on a routed board.
    ///
    /// The builder's route on a project of their own with a routed board and no bench: State
    /// supply, State load at each load's selected pad, Account for every supply and return,
    /// Calculate path, Set measured board copper, State estimated path twice, Replace estimated
    /// path with extracted elements, Set measured pad contact.
    ///
    /// Worked by hand with Ohm's and Kirchhoff's laws ([`rails`]): every track `ρ L / (w t)`, every
    /// via barrel `ρ l / (π t (d − t))`, ρ = 1.724e-8 Ω·m at 20 °C.
    #[test]
    fn path_calculations_split_branches_and_replace_an_estimated_path() {
        let (mut session, _) = Session::new_project("Tee", Seed::Experiment).expect("a project");
        let source = lince_ailuros_package::Role::Source;
        session.stage_source(BOARD, TEE.to_vec(), source).unwrap();
        state_supply(&mut session, "J1.1", "J1.2", 5.0, "bench supply display").unwrap();
        for (footprint, part, amps) in [
            ("c0ffee00-0000-4000-8000-000000000101", "U1", 0.5),
            ("c0ffee00-0000-4000-8000-000000000102", "U2", 1.0),
        ] {
            let pad = ObjectKey::BoardPad {
                board: BOARD.to_owned(),
                footprint: footprint.to_owned(),
                pad: "1".to_owned(),
            };
            let pin = selected_pin(&session, &pad).unwrap();
            assert_eq!(pin.label(), format!("{part}.1"));
            state_load(&mut session, pin, &format!("{part}.2"), amps, Some(4.9), "trial").unwrap();
        }

        // Followed through the board's copper, each branch its own element, and kept.
        let a = account_kept_in(&mut session, Some(20.0)).unwrap();
        let (u1, u2) = rails(70.0, None, 0.0);
        let volts = |a: &lince_ailuros_project::power::account::Account, part: &str| {
            a.loads.iter().find(|l| l.part == part).unwrap().volts
        };
        assert!(close(volts(&a, "U1"), u1), "{} against {u1}", volts(&a, "U1"));
        assert!(close(volts(&a, "U2"), u2));
        assert_eq!(a.pieces.len(), 10);
        let line = a.elements_line();
        assert!(line.contains("piece 1 of 2 (net VIN)"), "{line}");
        assert!(line.contains("supply of U1, U2") && line.contains("return of U1, U2"), "{line}");
        assert!(line.contains(&format!("{BOARD} sha256 ")), "each names its revision: {line}");
        assert!(a.losses_line().contains("nm on F.Cu–B.Cu"), "{}", a.losses_line());
        let kept = network::kept(&session).expect("kept").unwrap();
        assert_eq!(kept.losses().len(), 10);
        assert_eq!(kept.elements().len(), 10);
        let heat: f64 = kept.losses().iter().map(|(_, _, w)| w).sum();
        assert!(close(heat, a.conduction_w));

        // A selectable path: the T splits the trunk, and the branch to U1 carries nothing to U2.
        let to_u2 = calculate_in(&session, ("J1.1", "U2.1"), 1.0, Some(20.0)).unwrap();
        assert!(close(to_u2.ohms, 2.0 * track(20.0, 0.5, 70.0)));
        assert!(to_u2.series && to_u2.flows.len() == 2);
        let back = calculate_in(&session, ("U1.2", "J1.2"), 2.0, Some(20.0)).unwrap();
        let r = track(4.0, 0.25, 70.0) + via() + track(2.0, 0.25, 70.0) + track(20.0, 0.5, 70.0);
        assert!(close(back.ohms, r) && close(back.watts, 4.0 * r));
        assert_eq!(back.losses().len(), 4, "the via is one of its elements");
        let why = calculate_in(&session, ("J1.1", "J1.2"), 1.0, None).unwrap_err();
        assert!(why.contains("a path runs within one net"), "{why}");

        // Copper thickness, measured: every track doubles, the barrels keep their plating.
        let typed = ["35", "25", "annealed copper", "1.724e-8", "20", "0.00393"]
            .map(str::to_owned);
        set_board_copper_in(&mut session, "", &typed, (Stated::Measured, "cross-section"))
            .unwrap();
        let (u1, u2) = rails(35.0, None, 0.0);
        assert!(close(rail(&session, "U1"), u1) && close(rail(&session, "U2"), u2));
        let thin = calculate_in(&session, ("J1.1", "U2.1"), 1.0, Some(20.0)).unwrap();
        assert!(close(thin.ohms, 2.0 * to_u2.ohms));

        // Estimated paths stand for VIN, and nothing of its copper is counted with them.
        state_path_in(&mut session, ("J1.1", "U1.1"), 0.05, "typical").unwrap();
        state_path_in(&mut session, ("J1.1", "U2.1"), 0.03, "typical").unwrap();
        let (u1, u2) = rails(35.0, Some((0.5 * 0.05, 0.03)), 0.0);
        assert!(close(rail(&session, "U1"), u1) && close(rail(&session, "U2"), u2));
        let shown = calculate_in(&session, ("J1.1", "U1.1"), 1.0, Some(20.0)).unwrap();
        assert!(shown.text().contains("estimated: 2 stand(s) for this net"));

        // Replaced: the estimates' resistance leaves the account, the copper carries the net.
        let said = replace_path_in(&mut session, "U1.1", Some(20.0)).unwrap();
        assert!(said.contains("J1.1 → U1.1 (net VIN) 0.05 Ω"), "{said}");
        assert!(said.contains("J1.1 → U2.1 (net VIN) 0.03 Ω"), "{said}");
        let (u1, u2) = rails(35.0, None, 0.0);
        assert!(close(rail(&session, "U1"), u1) && close(rail(&session, "U2"), u2));
        let a = account_in(&session, Some(20.0)).unwrap();
        assert!(a.pieces.iter().all(|p| !p.what.starts_with("estimated path")));
        assert!(replace_path_in(&mut session, "U1.1", Some(20.0)).is_err());

        // A pad's contact where the supply's lead lands.
        set_pad_contact_in(&mut session, "J1.1", 0.01, (Stated::Measured, "four-wire meter"))
            .unwrap();
        let (u1, u2) = rails(35.0, None, 0.01);
        assert!(close(rail(&session, "U1"), u1) && close(rail(&session, "U2"), u2));
        // The kept network is stale now, never silently current; pressing the button keeps it.
        let kept = account_kept_in(&mut session, Some(20.0)).unwrap();
        assert_eq!(kept.pieces.len(), 11);
    }
}
