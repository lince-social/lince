//! The divider of Ailuros 10, taken from the one place that owns it.
//!
//! `lince_ecad::prototype` now ships the authoritative fixture: [`divider_sheet`] is the sheet,
//! [`divider_layout`] is the protoboard of `bench/contacts.csv` (columns A to E of each numbered
//! row form one strip, rows 1 to 8, with split supply rails beside them), `divider_bench` is that
//! sheet wired from the CSV literally, and [`divider_board`] is the routed Custom card. This
//! module adds only what the driver needs on top and **never builds a second copy of the
//! circuit** — Ailuros 10 forbids two independently editable descriptions of one design.
//!
//! Seven terminals, three intended groups:
//!
//! | Net | Terminals |
//! | --- | --- |
//! | `VIN` | J1.1, R1.1 |
//! | `SENSE` | J1.2, R1.2, R2.1 |
//! | `RET` | J1.3, R2.2 |
//!
//! `R1` and `R2` are two occurrences of **one** part, each stating its own nominal value on the
//! occurrence ([`lince_ecad::Instance::value`]). The authoritative owner of that value is the
//! KiCad symbol's `Value` property, edited through `kicad::edit`; `Instance::properties` is the
//! projection a study reads, never a second editable description.
//!
//! Two things this module does add to the shared fixture:
//!
//! - **The reference role on `J1.3`.** The shared parts state every terminal `Role::Passive`;
//!   Ailuros 13 names J1.3 as RET, the simulation reference. Declaring the role is how
//!   [`crate::driver::experiment::compile`] finds node 0 without reading a net name. It is applied
//!   through a guarded [`Document::edit`], so the shared fixture itself is untouched.
//! - **The wrong row.** Moving W1's `C6` end to `E3` joins `SENSE` to `RET` and strands `R1.2`,
//!   which is exactly what `bench_wrong_row` requires.

use lince_ecad::prototype::{
    self, Command, Prototype, Seat, Tip, divider_layout, divider_sheet,
};
#[cfg(test)]
use lince_ecad::VALUE;
use lince_ecad::{Document, Id, Pin, Role};

/// The document id the sheet, the bench and the board all share.
pub const DOCUMENT: Id = prototype::DIVIDER;

/// J1.1, the positive simulation input.
pub const J1_1: Pin = Pin {
    instance: 1,
    terminal: 1,
};
/// J1.2, the observed terminal.
#[cfg(test)]
pub const J1_2: Pin = Pin {
    instance: 1,
    terminal: 2,
};
/// J1.3, `RET`: the simulation reference.
pub const J1_3: Pin = Pin {
    instance: 1,
    terminal: 3,
};
/// R1.1, on `VIN`.
pub const R1_1: Pin = Pin {
    instance: 2,
    terminal: 1,
};
/// R1.2, on `SENSE`: the terminal the wrong row strands.
pub const R1_2: Pin = Pin {
    instance: 2,
    terminal: 2,
};
/// R2.1, on `SENSE`.
#[cfg(test)]
pub const R2_1: Pin = Pin {
    instance: 3,
    terminal: 1,
};
/// R2.2, on `RET`.
#[cfg(test)]
pub const R2_2: Pin = Pin {
    instance: 3,
    terminal: 2,
};

/// The three intended groups, by terminal identity and in the order the sheet names them. The
/// names are here for display only: every comparison keys on the pins.
#[cfg(test)]
pub const INTENDED: [(&str, &[Pin]); 3] = [
    ("VIN", &[J1_1, R1_1]),
    ("SENSE", &[J1_2, R1_2, R2_1]),
    ("RET", &[J1_3, R2_2]),
];

/// Declare `J1.3` the simulation reference on a copy of the shared sheet.
fn with_reference(mut document: Document) -> Result<Document, String> {
    let revision = document.revision();
    document.edit(revision, |d| {
        let part = d
            .instances
            .get(&J1_3.instance)
            .ok_or("J1 is not in the design")?
            .part;
        d.parts
            .get_mut(&part)
            .ok_or("J1's part is not in the design")?
            .terminals
            .get_mut(&J1_3.terminal)
            .ok_or("J1.3 is not a terminal of its part")?
            .role = Role::Reference;
        Ok(())
    })?;
    Ok(document)
}

/// The divider sheet with `J1.3` carrying the reference role.
pub fn divider() -> Result<Document, String> {
    with_reference(divider_sheet()?)
}

/// The same sheet with `R1` and `R2` stating the nominal values `r1` and `r2`.
///
/// They remain two occurrences of one part: the value lives on the occurrence, which is what lets
/// one resistor be edited without touching the other.
#[cfg(test)]
pub fn sheet(r1: &str, r2: &str) -> Result<Document, String> {
    let mut document = divider()?;
    let revision = document.revision();
    let (first, second) = (r1.to_owned(), r2.to_owned());
    document.edit(revision, move |d| {
        for (instance, value) in [(R1_1.instance, first), (R2_1.instance, second)] {
            d.instances
                .get_mut(&instance)
                .ok_or("the occurrence is not in the design")?
                .properties
                .insert(VALUE.to_owned(), value);
        }
        Ok(())
    })?;
    Ok(document)
}

/// The sheet with `R2`'s model replaced by one the native evaluator has no equations for.
///
/// `R2` is repointed at a part of its own whose symbol the project's library does not declare, so
/// it stays `PartModel::Other` with both of its terminals intact. The topology is unchanged, which
/// is what makes the unsupported model reportable at its own pins rather than as a hole.
#[cfg(test)]
pub fn unsupported(symbol: &str) -> Result<Document, String> {
    let mut document = divider()?;
    let revision = document.revision();
    let symbol = symbol.to_owned();
    document.edit(revision, move |d| {
        let source = d
            .instances
            .get(&R2_1.instance)
            .ok_or("R2 is not in the design")?
            .part;
        let mut part = d
            .parts
            .get(&source)
            .ok_or("R2's part is not in the design")?
            .clone();
        part.symbol = symbol;
        let fresh = d.parts.keys().next_back().map_or(1, |id| id + 1);
        d.parts.insert(fresh, part);
        d.instances
            .get_mut(&R2_1.instance)
            .ok_or("R2 is not in the design")?
            .part = fresh;
        Ok(())
    })?;
    Ok(document)
}

/// The routed Custom card, with `J1.3` carrying the reference role.
#[cfg(test)]
pub fn divider_board() -> Result<Document, String> {
    with_reference(prototype::divider_board()?)
}

/// `document` on the bench's protoboard with nothing seated.
///
/// The Custom card's resistors are surface-mount: their leads have no hole, so no protoboard takes
/// them (the bench refuses "only through-hole leads may be inserted"). The card is read with an
/// empty bench, which leaves copper as the only thing its routed graph can come from.
#[cfg(test)]
pub fn unseated(document: &Document) -> Prototype {
    Prototype::on(DOCUMENT, document, divider_layout())
}

/// The bench of `bench/contacts.csv`, rebound onto `document`.
///
/// The seats and jumpers are the ones `lince_ecad::prototype::divider_bench` authored from the
/// CSV; they are replayed here by **terminal identity** onto this revision of the sheet, which is
/// what Ailuros Workbench asks for when a sheet edit invalidates a pinned assembly. Every edit
/// goes through [`Prototype::accept`], the guarded acceptance path, so replaying the bench never
/// rewrites the sheet.
pub fn divider_bench(document: &Document) -> Result<Prototype, String> {
    let (_, authored) = prototype::divider_bench()?;
    let mut p = Prototype::on(DOCUMENT, document, divider_layout());
    for (&instance, pose) in authored.seats() {
        p.accept(
            document,
            p.revision(),
            &Command::Seat {
                instance,
                pose: Seat {
                    anchor_terminal: pose.anchor_terminal,
                    anchor_hole: pose.anchor_hole.clone(),
                    quarter_turns: pose.quarter_turns,
                },
            },
        )?;
    }
    for (&id, wire) in authored.jumpers() {
        p.accept(
            document,
            p.revision(),
            &Command::Attach {
                id,
                wire: wire.clone(),
            },
        )?;
    }
    Ok(p)
}

/// The jumper the wrong row moves: W1, which carries `SENSE` across to `R1.2`.
pub const W1: Id = 1;
/// The hole W1's far end is moved to for the deliberate wrong row.
pub const WRONG_ROW: &str = "E3";

/// The command that moves W1's `C6` end to [`WRONG_ROW`]. It is an explicit edit of the **bench**:
/// observing its consequence never edits the sheet.
pub fn wrong_row() -> Command {
    Command::Reconnect {
        id: W1,
        tip: Tip::End,
        hole: WRONG_ROW.to_string(),
    }
}

/// The bench with W1 on the wrong row: `SENSE` joined to `RET`, and `R1.2` stranded.
pub fn divider_bench_wrong_row(document: &Document) -> Result<Prototype, String> {
    let mut p = divider_bench(document)?;
    p.accept(document, p.revision(), &wrong_row())?;
    Ok(p)
}
